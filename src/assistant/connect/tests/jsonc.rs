//! The JSONC editor: reading as written, cutting new text in, and taking it out again exactly.

use serde_json::{Value, json};

use super::super::jsonc::Doc;

fn entry() -> Value {
    json!({ "command": "/bin/n", "args": ["mcp"] })
}

fn set(text: &str, path: &[&str]) -> String {
    Doc::parse(text).unwrap().set(path, &entry()).unwrap()
}

fn remove(text: &str, path: &[&str]) -> String {
    Doc::parse(text).unwrap().remove(path).unwrap()
}

#[test]
fn reads_comments_trailing_commas_and_a_byte_order_mark() {
    let text = "\u{feff}{\n  // theme\n  \"theme\": \"dark\", /* why */\n  \"list\": [1, 2,],\n}\n";
    let doc = Doc::parse(text).unwrap();
    assert!(doc.has_comments());
    assert_eq!(doc.get(&["theme"]), Some(json!("dark")));
    assert_eq!(doc.get(&["list"]), Some(json!([1, 2])));
    assert_eq!(doc.get(&["nope"]), None);
    assert!(!Doc::parse("{\"a\": \"// not a comment\"}").unwrap().has_comments());
}

#[test]
fn refuses_what_is_not_json_and_says_where() {
    let error = |text: &str| Doc::parse(text).err().unwrap();
    assert!(
        error("{\n  \"a\": 1\n  \"b\": 2\n}").contains("line 3, column 3"),
        "{}",
        error("{\n  \"a\": 1\n  \"b\": 2\n}")
    );
    assert!(error("[1, 2]").contains("isn't a JSON object"));
    assert!(error("{\"a\": \"never ends}").contains("never ends"));
    assert!(error("{\"a\": 1} extra").contains("more text"));
    assert!(error("{\"a\": /* open").contains("comment"));
    assert!(error("{\"a\": nope}").contains("unexpected"));
    assert!(error("{\"a\": 1").contains("ends too early") || error("{\"a\": 1").contains("expected"));
    assert!(error("{ a: 1 }").contains("expected a key"));
}

#[test]
fn adds_after_the_last_member_and_keeps_its_comment_on_its_line() {
    let before = "{\n  \"theme\": \"dark\", // keep me\n  \"font\": 14 // and me\n}\n";
    let after = set(before, &["mcpServers", "notchbase"]);
    let expected = "{\n  \"theme\": \"dark\", // keep me\n  \"font\": 14, // and me\n  \"mcpServers\": {\n    \"notchbase\": {\n      \"command\": \"/bin/n\",\n      \"args\": [\"mcp\"]\n    }\n  }\n}\n";
    assert_eq!(after, expected);
    assert_eq!(remove(&after, &["mcpServers", "notchbase"]), before);
}

#[test]
fn keeps_a_trailing_comma_style() {
    let before = "{\n  \"a\": 1,\n  \"b\": 2,\n}\n";
    let after = set(before, &["notchbase"]);
    assert_eq!(
        after,
        "{\n  \"a\": 1,\n  \"b\": 2,\n  \"notchbase\": {\n    \"command\": \"/bin/n\",\n    \"args\": [\"mcp\"]\n  },\n}\n"
    );
    assert_eq!(remove(&after, &["notchbase"]), before);
}

#[test]
fn follows_tabs_and_windows_line_breaks() {
    let before = "{\r\n\t\"a\": 1\r\n}\r\n";
    let after = set(before, &["notchbase"]);
    assert_eq!(
        after,
        "{\r\n\t\"a\": 1,\r\n\t\"notchbase\": {\r\n\t\t\"command\": \"/bin/n\",\r\n\t\t\"args\": [\"mcp\"]\r\n\t}\r\n}\r\n"
    );
    assert_eq!(remove(&after, &["notchbase"]), before);
}

#[test]
fn follows_four_space_indents() {
    let before = "{\n    \"a\": {\n        \"b\": 1\n    }\n}";
    let after = set(before, &["a", "notchbase"]);
    assert_eq!(
        after,
        "{\n    \"a\": {\n        \"b\": 1,\n        \"notchbase\": {\n            \"command\": \"/bin/n\",\n            \"args\": [\"mcp\"]\n        }\n    }\n}"
    );
    assert_eq!(remove(&after, &["a", "notchbase"]), before);
}

#[test]
fn adds_inline_when_the_object_is_on_one_line() {
    let before = "{\"a\": 1}";
    let after = set(before, &["notchbase"]);
    assert_eq!(after, "{\"a\": 1, \"notchbase\": {\"command\": \"/bin/n\", \"args\": [\"mcp\"]}}");
    assert_eq!(remove(&after, &["notchbase"]), before);
}

#[test]
fn fills_an_empty_object() {
    assert_eq!(
        set("{}\n", &["notchbase"]),
        "{\n  \"notchbase\": {\n    \"command\": \"/bin/n\",\n    \"args\": [\"mcp\"]\n  }\n}\n"
    );
    let nested = set("{\n  \"mcpServers\": {}\n}\n", &["mcpServers", "notchbase"]);
    assert_eq!(
        nested,
        "{\n  \"mcpServers\": {\n    \"notchbase\": {\n      \"command\": \"/bin/n\",\n      \"args\": [\"mcp\"]\n    }\n  }\n}\n"
    );
}

#[test]
fn creates_the_objects_on_the_way() {
    let after = set("{\n  \"a\": 1\n}\n", &["x", "y", "z"]);
    assert_eq!(
        after,
        "{\n  \"a\": 1,\n  \"x\": {\n    \"y\": {\n      \"z\": {\n        \"command\": \"/bin/n\",\n        \"args\": [\"mcp\"]\n      }\n    }\n  }\n}\n"
    );
    assert_eq!(remove(&after, &["x", "y", "z"]), "{\n  \"a\": 1\n}\n");
}

#[test]
fn replaces_a_value_in_place_and_leaves_an_equal_one() {
    let before = "{\n  \"s\": {\n    \"command\": \"/old\", // here\n    \"env\": {}\n  }\n}\n";
    let doc = Doc::parse(before).unwrap();
    let after = doc.set(&["s", "command"], &json!("/new path/n")).unwrap();
    assert_eq!(after, "{\n  \"s\": {\n    \"command\": \"/new path/n\", // here\n    \"env\": {}\n  }\n}\n");
    assert_eq!(doc.set(&["s", "command"], &json!("/old")).unwrap(), before);
}

#[test]
fn refuses_to_go_through_something_that_is_not_an_object() {
    let doc = Doc::parse("{\n  \"mcpServers\": [1]\n}\n").unwrap();
    assert!(doc.set(&["mcpServers", "notchbase"], &entry()).unwrap_err().contains("isn't an object"));
    let doc = Doc::parse("{\"mcpServers\": null}").unwrap();
    assert!(doc.set(&["mcpServers", "notchbase"], &entry()).is_err());
}

#[test]
fn removes_the_first_middle_and_last_of_several() {
    let text = "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}\n";
    assert_eq!(remove(text, &["a"]), "{\n  \"b\": 2,\n  \"c\": 3\n}\n");
    assert_eq!(remove(text, &["b"]), "{\n  \"a\": 1,\n  \"c\": 3\n}\n");
    assert_eq!(remove(text, &["c"]), "{\n  \"a\": 1,\n  \"b\": 2\n}\n");
    let inline = "{\"a\": 1, \"b\": 2, \"c\": 3}";
    assert_eq!(remove(inline, &["a"]), "{\"b\": 2, \"c\": 3}");
    assert_eq!(remove(inline, &["b"]), "{\"a\": 1, \"c\": 3}");
    assert_eq!(remove(inline, &["c"]), "{\"a\": 1, \"b\": 2}");
}

#[test]
fn removing_the_only_member_prunes_the_objects_it_leaves_empty() {
    let text =
        "{\n  \"keep\": true,\n  \"mcpServers\": {\n    \"notchbase\": {\n      \"command\": \"x\"\n    }\n  }\n}\n";
    assert_eq!(remove(text, &["mcpServers", "notchbase"]), "{\n  \"keep\": true\n}\n");
    let only = "{\n  \"mcpServers\": {\n    \"notchbase\": {}\n  }\n}\n";
    let after = remove(only, &["mcpServers", "notchbase"]);
    assert!(Doc::parse(&after).unwrap().is_bare_object(&[]), "{after:?}");
}

#[test]
fn removal_leaves_other_servers_and_comments_alone() {
    let text = "{\n  // servers\n  \"mcpServers\": {\n    \"blender\": { \"command\": \"b\" }, // 3d\n    \"notchbase\": { \"command\": \"x\" }\n  }\n}\n";
    assert_eq!(
        remove(text, &["mcpServers", "notchbase"]),
        "{\n  // servers\n  \"mcpServers\": {\n    \"blender\": { \"command\": \"b\" } // 3d\n  }\n}\n"
    );
}

#[test]
fn add_then_remove_gives_back_the_text_for_many_layouts() {
    let layouts = [
        "{}",
        "{ }\n",
        "{\n}\n",
        "{\n  \"a\": 1\n}",
        "{\"a\":1}",
        "{ \"a\": [1, 2, 3], \"b\": { \"c\": null } }\n",
        "// settings\n{\n  /* first */ \"a\": 1, // one\n  \"b\": [\n    1,\n    2\n  ]\n  // end\n}\n",
        "\u{feff}{\n  \"a\": \"é\"\n}\n",
        "{\r\n  \"a\": 1,\r\n  \"b\": {\r\n    \"c\": 2\r\n  }\r\n}\r\n",
        "{\n\t\"a\": 1,\n\t\"mcpServers\": {\n\t\t\"other\": { \"command\": \"o\" }\n\t}\n}\n",
        "{\n  \"a\": 1, \"b\": 2,\n  \"c\": 3\n}\n",
    ];
    for text in layouts {
        for path in [vec!["notchbase"], vec!["mcpServers", "notchbase"], vec!["a", "notchbase"]] {
            let doc = Doc::parse(text).unwrap();
            let Ok(after) = doc.set(&path, &entry()) else { continue };
            let reread = Doc::parse(&after).unwrap_or_else(|why| panic!("{why}\n{after}"));
            assert_eq!(reread.get(&path), Some(entry()), "{text:?} {path:?}\n{after}");
            let restored = remove(&after, &path);
            let restored_doc = Doc::parse(&restored).unwrap();
            assert_eq!(restored_doc.get(&[]), doc.get(&[]), "{text:?} {path:?}\n{after}\n{restored}");
            // Layouts whose objects were empty may come back with different spacing inside the braces, nothing else.
            if !matches!(text, "{}" | "{ }\n" | "{\n}\n") {
                assert_eq!(restored, text, "{path:?}\n{after}");
            }
        }
    }
}

#[test]
fn only_our_spot_changes() {
    let text =
        "{\n  // keep\n  \"a\": [1, 2],\n  \"mcpServers\": {\n    \"x\": { \"command\": \"y\" }\n  },\n  \"z\": 1\n}\n";
    let after = set(text, &["mcpServers", "notchbase"]);
    // Every byte of the original is in the shared start or the shared end; the new text sits in between.
    let start = text.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
    let end = text.bytes().rev().zip(after.bytes().rev()).take_while(|(a, b)| a == b).count().min(text.len() - start);
    assert_eq!(start + end, text.len(), "{after}");
    assert!(after.len() > text.len() + 40);
}

#[test]
fn bare_object_means_nothing_inside_not_even_a_comment() {
    let doc = Doc::parse("{\"a\": {}, \"b\": { /* x */ }, \"c\": {\"d\": 1}}").unwrap();
    assert!(doc.is_bare_object(&["a"]));
    assert!(!doc.is_bare_object(&["b"]));
    assert!(!doc.is_bare_object(&["c"]));
    assert!(!doc.is_bare_object(&["missing"]));
}
