//! The two handshakes, tool listing, and how unknown things are answered.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;

const TOOLS: [&str; 4] = ["notch_notify", "notch_progress", "notch_done", "notch_ask"];

fn initialize(session: &mut Session, version: &str) -> Value {
    session.ask(
        1,
        "initialize",
        json!({ "protocolVersion": version, "capabilities": {}, "clientInfo": { "name": "legacy-client", "version": "2" } }),
    )
}

#[test]
fn legacy_handshake_answers_the_clients_version() {
    for version in ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"] {
        let mut session = Session::start(Script::Accept);
        let reply = initialize(&mut session, version);
        assert_eq!(reply["result"]["protocolVersion"], version);
        assert_eq!(reply["result"]["serverInfo"]["name"], "notchbase");
        assert_eq!(reply["result"]["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(reply["result"]["capabilities"], json!({ "tools": {} }));
        assert!(reply["result"]["instructions"].as_str().is_some_and(|text| text.contains("notch_ask")));
        assert!(reply["result"].get("resultType").is_none(), "a legacy result has no resultType");
        session.finish();
    }
}

#[test]
fn legacy_handshake_offers_the_newest_when_it_cant_match() {
    for version in ["1999-01-01", "2026-07-28", "latest"] {
        let mut session = Session::start(Script::Accept);
        assert_eq!(initialize(&mut session, version)["result"]["protocolVersion"], "2025-11-25");
        session.finish();
    }
}

#[test]
fn initialize_needs_a_version() {
    let mut session = Session::start(Script::Accept);
    let reply = session.ask(1, "initialize", json!({ "capabilities": {} }));
    assert_eq!(reply["error"]["code"], -32602);
    let reply = session.ask(2, "initialize", json!(null));
    assert_eq!(reply["error"]["code"], -32602);
    session.finish();
}

#[test]
fn the_initialized_notification_gets_no_answer_and_ping_does() {
    let mut session = Session::start(Script::Accept);
    initialize(&mut session, "2025-11-25");
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    session.quiet();
    assert_eq!(session.ask(7, "ping", json!(null))["result"], json!({}));
    assert_eq!(session.ask(8, "ping", json!({}))["result"], json!({}));
    session.finish();
}

#[test]
fn the_modern_flow_discovers_without_a_handshake() {
    let mut session = Session::start(Script::Accept);
    let reply = session.ask(1, "server/discover", json!({ "_meta": modern_meta() }));
    let result = &reply["result"];
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(result["capabilities"], json!({ "tools": {} }));
    assert_eq!(result["cacheScope"], "public");
    assert!(result["ttlMs"].as_u64().is_some());
    assert_eq!(result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "notchbase");
    assert!(result["instructions"].as_str().is_some());
    session.finish();
}

#[test]
fn discover_without_meta_still_answers() {
    let mut session = Session::start(Script::Accept);
    let reply = session.ask(1, "server/discover", json!(null));
    assert!(reply["result"]["supportedVersions"].is_array(), "{reply}");
    session.finish();
}

#[test]
fn modern_results_carry_a_result_type_and_legacy_ones_dont() {
    let mut session = Session::start(Script::Accept);
    let modern = session.ask(1, "tools/list", json!({ "_meta": modern_meta() }));
    assert_eq!(modern["result"]["resultType"], "complete");
    assert!(modern["result"]["ttlMs"].is_u64());
    assert_eq!(modern["result"]["cacheScope"], "public");
    let legacy = session.ask(2, "tools/list", json!({}));
    assert!(legacy["result"].get("resultType").is_none());
    assert!(legacy["result"].get("ttlMs").is_none());
    assert_eq!(legacy["result"]["tools"], modern["result"]["tools"], "the tool list must not vary by era");
    session.finish();
}

#[test]
fn a_modern_tool_call_is_served_without_initialize() {
    let mut session = Session::start(Script::Accept);
    let reply = session.ask(
        1,
        "tools/call",
        json!({ "name": "notch_notify", "arguments": { "title": "Hi" }, "_meta": modern_meta() }),
    );
    assert_eq!(reply["result"]["resultType"], "complete");
    assert_eq!(reply["result"]["isError"], false);
    // The client name comes from the request's own meta.
    let Request::Notify { client, .. } = &session.stub.requests()[0] else { panic!("not a notice") };
    assert_eq!(client, "modern-client");
    session.finish();
}

#[test]
fn an_unknown_version_is_rejected_with_what_we_serve() {
    let mut session = Session::start(Script::Accept);
    let meta = json!({ "io.modelcontextprotocol/protocolVersion": "1900-01-01" });
    let reply = session.ask(1, "tools/list", json!({ "_meta": meta }));
    assert_eq!(reply["error"]["code"], -32022);
    assert_eq!(reply["error"]["data"]["requested"], "1900-01-01");
    let supported = reply["error"]["data"]["supported"].as_array().unwrap();
    assert_eq!(supported[0], "2026-07-28");
    assert!(supported.contains(&json!("2025-11-25")));
    let meta = json!({ "io.modelcontextprotocol/protocolVersion": 5 });
    assert_eq!(session.ask(2, "tools/list", json!({ "_meta": meta }))["error"]["code"], -32602);
    session.finish();
}

#[test]
fn a_request_naming_an_older_version_is_served_as_that_version() {
    let mut session = Session::start(Script::Accept);
    let meta = json!({ "io.modelcontextprotocol/protocolVersion": "2025-11-25" });
    let reply = session.ask(1, "tools/list", json!({ "_meta": meta }));
    assert!(reply["result"]["tools"].is_array());
    assert!(reply["result"].get("resultType").is_none());
    session.finish();
}

#[test]
fn lists_the_four_tools_in_a_fixed_order() {
    let mut session = Session::start(Script::Accept);
    let reply = session.ask(1, "tools/list", json!({}));
    let tools = reply["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOLS);
    assert!(reply["result"].get("nextCursor").is_none());
    // A cursor is accepted and changes nothing.
    assert_eq!(session.ask(2, "tools/list", json!({ "cursor": "x" }))["result"]["tools"], reply["result"]["tools"]);
    for tool in tools {
        assert!(tool["title"].is_string() && tool["description"].as_str().unwrap().len() > 60, "{tool}");
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(tool["annotations"]["readOnlyHint"], false);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert_eq!(tool["annotations"]["openWorldHint"], false);
        let properties = tool["inputSchema"]["properties"].as_object().unwrap();
        for required in tool["inputSchema"]["required"].as_array().unwrap() {
            assert!(properties.contains_key(required.as_str().unwrap()), "{tool}");
        }
        for (name, property) in properties {
            assert!(property["description"].as_str().is_some_and(|text| text.len() > 10), "{name} has no description");
        }
    }
    session.finish();
}

#[test]
fn the_schemas_use_only_keywords_every_model_api_takes() {
    const ALLOWED: [&str; 10] = [
        "type",
        "description",
        "enum",
        "items",
        "required",
        "properties",
        "minimum",
        "maximum",
        "minItems",
        "maxItems",
    ];
    fn walk(schema: &Value, seen: &mut BTreeSet<String>, path: &str) {
        let Some(object) = schema.as_object() else { return };
        for (key, value) in object {
            // Property names are free, everything else is a keyword.
            if path.ends_with("properties") {
                walk(value, seen, &format!("{path}.{key}"));
                continue;
            }
            assert!(ALLOWED.contains(&key.as_str()), "keyword {key} at {path} isn't portable");
            seen.insert(key.clone());
            match key.as_str() {
                "properties" => walk(value, seen, &format!("{path}.properties")),
                "items" => walk(value, seen, &format!("{path}.items")),
                _ => {}
            }
        }
    }
    let mut session = Session::start(Script::Accept);
    let reply = session.ask(1, "tools/list", json!({}));
    let mut seen = BTreeSet::new();
    for tool in reply["result"]["tools"].as_array().unwrap() {
        walk(&tool["inputSchema"], &mut seen, tool["name"].as_str().unwrap());
    }
    for keyword in ["enum", "items", "minItems", "maxItems", "minimum", "maximum"] {
        assert!(seen.contains(keyword), "no schema uses {keyword}, so the walk checks nothing about it");
    }
    session.finish();
}

#[test]
fn the_schemas_state_the_limits_the_server_enforces() {
    let mut session = Session::start(Script::Accept);
    let reply = session.ask(1, "tools/list", json!({}));
    let ask = &reply["result"]["tools"][3]["inputSchema"]["properties"];
    assert_eq!(ask["options"]["minItems"], 2);
    assert_eq!(ask["options"]["maxItems"], 4);
    assert_eq!(ask["wait_seconds"]["maximum"], 2);
    assert_eq!(reply["result"]["tools"][1]["inputSchema"]["properties"]["fraction"]["maximum"], 1);
    session.finish();
}

#[test]
fn unknown_methods_are_method_not_found_and_unknown_notifications_are_ignored() {
    let mut session = Session::start(Script::Accept);
    for method in ["resources/list", "prompts/list", "logging/setLevel", "completion/complete", "tasks/get", "nope"] {
        assert_eq!(session.ask(1, method, json!({}))["error"]["code"], -32601, "{method}");
    }
    session.send(&json!({ "jsonrpc": "2.0", "method": "notifications/roots/list_changed" }));
    session.send(&json!({ "jsonrpc": "2.0", "method": "made/up", "params": { "a": 1 } }));
    session.quiet();
    // A notification is never answered, not even with an error.
    session.send(&json!({ "jsonrpc": "2.0", "method": "tools/list" }));
    session.quiet();
    session.finish();
}

#[test]
fn a_client_response_to_a_request_we_never_sent_is_ignored() {
    let mut session = Session::start(Script::Accept);
    session.send(&json!({ "jsonrpc": "2.0", "id": 99, "result": { "action": "accept" } }));
    session.send(&json!({ "jsonrpc": "2.0", "id": 100, "error": { "code": -1, "message": "no" } }));
    session.quiet();
    assert_eq!(session.ask(1, "ping", json!({}))["result"], json!({}));
    session.finish();
}

#[test]
fn ids_come_back_as_they_went_out() {
    let mut session = Session::start(Script::Accept);
    session.send(&json!({ "jsonrpc": "2.0", "id": "abc", "method": "ping" }));
    assert_eq!(session.read()["id"], "abc");
    session.send(&json!({ "jsonrpc": "2.0", "id": 4.0, "method": "ping" }));
    assert_eq!(session.read()["id"], json!(4.0));
    session.send(&json!({ "jsonrpc": "2.0", "id": -3, "method": "ping" }));
    assert_eq!(session.read()["id"], -3);
    session.finish();
}
