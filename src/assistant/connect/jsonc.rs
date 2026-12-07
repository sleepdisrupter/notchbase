//! A JSON file read as it is written, comments and trailing commas included, and edited by cutting new text into it.
//! Nothing outside the edited spot is rewritten, so the rest of the file stays byte for byte as the person left it.

use serde_json::{Map, Value};

const BOM: &str = "\u{feff}";
const MAX_DEPTH: usize = 64;

pub(super) struct Doc {
    text: String,
    root: Node,
    comments: bool,
}

struct Node {
    start: usize,
    end: usize,
    kind: Kind,
}

enum Kind {
    Object(Vec<Member>),
    Array(Vec<Node>),
    Scalar,
}

struct Member {
    key: String,
    start: usize,
    value: Node,
}

impl Doc {
    /// Reads a document whose top level must be an object. Errors say where, in words.
    pub(super) fn parse(text: &str) -> Result<Doc, String> {
        let mut reader = Reader { text, pos: if text.starts_with(BOM) { BOM.len() } else { 0 }, comments: false };
        reader.skip_space()?;
        let root = reader.value(0)?;
        reader.skip_space()?;
        if reader.pos < text.len() {
            return Err(reader.fail("more text after the end"));
        }
        if !matches!(root.kind, Kind::Object(_)) {
            return Err("the file isn't a JSON object".to_string());
        }
        Ok(Doc { text: text.to_string(), root, comments: reader.comments })
    }

    /// Whether the file has any comments, which a strict reader would choke on.
    pub(super) fn has_comments(&self) -> bool {
        self.comments
    }

    /// The value at a path of object keys, as plain data. `None` when some key on the way is missing.
    pub(super) fn get(&self, path: &[&str]) -> Option<Value> {
        let node = self.find(path)?;
        Some(self.value_of(node))
    }

    /// Whether the object at the path has no members and nothing else inside, not even a comment.
    pub(super) fn is_bare_object(&self, path: &[&str]) -> bool {
        let Some(node) = self.find(path) else { return false };
        match &node.kind {
            Kind::Object(members) => members.is_empty() && self.text[node.start + 1..node.end - 1].trim().is_empty(),
            _ => false,
        }
    }

    /// The items of the array at the path, as plain data. `None` when there is no array there.
    pub(super) fn items(&self, path: &[&str]) -> Option<Vec<Value>> {
        let node = self.find(path)?;
        let Kind::Array(items) = &node.kind else { return None };
        Some(items.iter().map(|item| self.value_of(item)).collect())
    }

    /// Adds `value` as the last item of the array at the path, making the array (and the objects on the way) when it
    /// isn't there. The items already in it, and their comments and layout, stay as they are.
    pub(super) fn push(&self, path: &[&str], value: &Value) -> Result<String, String> {
        let Some(node) = self.find(path) else { return self.set(path, &Value::Array(vec![value.clone()])) };
        let Kind::Array(items) = &node.kind else {
            return Err(format!("\"{}\" in the file isn't a list", path.join(".")));
        };
        let layout = Layout::of(&self.text);
        let Some(last) = items.last() else {
            let indent = self.line_indent(node.start);
            if self.text[node.start + 1..node.end - 1].trim().is_empty() {
                let body = layout.render(&Value::Array(vec![value.clone()]), &indent, false);
                return Ok(splice(&self.text, node.start, node.end, &body));
            }
            // Only comments inside: keep them, and put the item after them.
            let body = layout.render(value, &indent, false);
            return Ok(splice(&self.text, node.end - 1, node.end - 1, &body));
        };
        let comma = self.comma_after(last.end);
        let after = comma.map_or(last.end, |at| at + 1);
        let first_on_line = self.text[..last.start].trim_end_matches([' ', '\t']).ends_with('\n');
        if let (true, Some(line_end)) = (first_on_line, self.line_end_if_quiet(after)) {
            let indent = self.line_indent(last.start);
            let item = layout.render(value, &indent, false);
            let mut out = String::with_capacity(self.text.len() + item.len() + 8);
            out.push_str(&self.text[..last.end]);
            if comma.is_none() {
                out.push(',');
            }
            out.push_str(&self.text[last.end..line_end]);
            out.push_str(layout.eol);
            out.push_str(&indent);
            out.push_str(&item);
            if comma.is_some() {
                out.push(',');
            }
            out.push_str(&self.text[line_end..]);
            return Ok(out);
        }
        let item = layout.render(value, &self.line_indent(last.start), true);
        Ok(match comma {
            Some(at) => splice(&self.text, at + 1, at + 1, &format!(" {item},")),
            None => splice(&self.text, last.end, last.end, &format!(", {item}")),
        })
    }

    /// Takes out every item of the array at the path that `drop` picks, each with its comma and its line. An array
    /// left with nothing in it (not even a comment) goes too, and so does any object that held only it.
    pub(super) fn remove_items(&self, path: &[&str], drop: &dyn Fn(&Value) -> bool) -> Result<String, String> {
        let mut text = self.text.clone();
        loop {
            let doc = Doc::parse(&text)?;
            let Some(Node { kind: Kind::Array(items), start, .. }) = doc.find(path) else { return Ok(text) };
            let Some(index) = items.iter().position(|item| drop(&doc.value_of(item))) else { break };
            let spans: Vec<(usize, usize)> = items.iter().map(|item| (item.start, item.end)).collect();
            text = doc.cut(*start, &spans, index);
        }
        let doc = Doc::parse(&text)?;
        match doc.find(path) {
            Some(node @ Node { kind: Kind::Array(items), .. })
                if items.is_empty() && doc.text[node.start + 1..node.end - 1].trim().is_empty() =>
            {
                doc.remove(path)
            }
            _ => Ok(text),
        }
    }

    fn find(&self, path: &[&str]) -> Option<&Node> {
        let mut node = &self.root;
        for key in path {
            let Kind::Object(members) = &node.kind else { return None };
            node = &members.iter().rev().find(|member| member.key == *key)?.value;
        }
        Some(node)
    }

    fn value_of(&self, node: &Node) -> Value {
        match &node.kind {
            Kind::Object(members) => {
                let mut map = Map::new();
                for member in members {
                    map.insert(member.key.clone(), self.value_of(&member.value));
                }
                Value::Object(map)
            }
            Kind::Array(_) => {
                serde_json::from_str(&strip_for_value(&self.text[node.start..node.end])).unwrap_or(Value::Null)
            }
            Kind::Scalar => serde_json::from_str(&self.text[node.start..node.end]).unwrap_or(Value::Null),
        }
    }

    /// Puts `value` at the path, making the objects on the way. Changes only what's needed: an existing equal value
    /// is left alone, a different one is replaced in place, and a missing one is added after the last sibling.
    pub(super) fn set(&self, path: &[&str], value: &Value) -> Result<String, String> {
        let layout = Layout::of(&self.text);
        let mut node = &self.root;
        let mut indent = String::new();
        for (depth, key) in path.iter().enumerate() {
            let Kind::Object(members) = &node.kind else {
                return Err(format!("\"{}\" in the file isn't an object", path[..depth].join(".")));
            };
            match members.iter().rev().find(|member| member.key == *key) {
                Some(member) => {
                    indent = self.line_indent(member.start);
                    if depth + 1 == path.len() {
                        if self.value_of(&member.value) == *value {
                            return Ok(self.text.clone());
                        }
                        let body = layout.render(value, &indent, false);
                        return Ok(splice(&self.text, member.value.start, member.value.end, &body));
                    }
                    node = &member.value;
                }
                None => {
                    let wrapped = path[depth + 1..].iter().rev().fold(value.clone(), |inner, key| {
                        let mut map = Map::new();
                        map.insert(key.to_string(), inner);
                        Value::Object(map)
                    });
                    return Ok(self.insert(node, &indent, key, &wrapped, &layout));
                }
            }
        }
        Ok(self.text.clone())
    }

    /// Takes out the member at the path, with its comma and its line, then any object that is left empty by it.
    pub(super) fn remove(&self, path: &[&str]) -> Result<String, String> {
        let mut text = self.text.clone();
        let mut path = path.to_vec();
        loop {
            let doc = Doc::parse(&text)?;
            let Some((last, parents)) = path.split_last() else { return Ok(text) };
            let Some(Node { kind: Kind::Object(members), .. }) = doc.find(parents) else { return Ok(text) };
            let Some(index) = members.iter().rposition(|member| member.key == *last) else { return Ok(text) };
            text = doc.without(parents, index);
            if parents.is_empty() || !Doc::parse(&text)?.is_bare_object(parents) {
                return Ok(text);
            }
            path.pop();
        }
    }

    fn line_indent(&self, at: usize) -> String {
        let start = self.text[..at].rfind('\n').map_or(0, |newline| newline + 1);
        self.text[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect()
    }

    /// Adds `key: value` as the last member of the object node.
    fn insert(&self, object: &Node, key_indent: &str, key: &str, value: &Value, layout: &Layout) -> String {
        let Kind::Object(members) = &object.kind else { return self.text.clone() };
        let key = serde_json::to_string(key).unwrap_or_default();
        let Some(last) = members.last() else {
            let base = self.line_indent(object.start);
            let inner = format!("{base}{}", layout.unit);
            let member = format!("{key}: {}", layout.render(value, &inner, false));
            let body = format!("{eol}{inner}{member}{eol}{base}", eol = layout.eol);
            let from = object.start + 1;
            let to = if self.text[from..object.end - 1].trim().is_empty() { object.end - 1 } else { from };
            return splice(&self.text, from, to, &body);
        };
        let comma = self.comma_after(last.value.end);
        let after = comma.map_or(last.value.end, |at| at + 1);
        let first_on_line = self.text[..last.start].trim_end_matches([' ', '\t']).ends_with('\n');
        let line_end = self.line_end_if_quiet(after);
        match (first_on_line, line_end) {
            (true, Some(line_end)) => {
                let indent = self.line_indent(last.start);
                let member = format!("{key}: {}", layout.render(value, &indent, false));
                let tail = if comma.is_some() { "," } else { "" };
                let mut out = String::with_capacity(self.text.len() + member.len() + 8);
                out.push_str(&self.text[..last.value.end]);
                if comma.is_none() {
                    out.push(',');
                }
                out.push_str(&self.text[last.value.end..line_end]);
                out.push_str(layout.eol);
                out.push_str(&indent);
                out.push_str(&member);
                out.push_str(tail);
                out.push_str(&self.text[line_end..]);
                out
            }
            _ => {
                let member = format!("{key}: {}", layout.render(value, key_indent, true));
                match comma {
                    Some(at) => splice(&self.text, at + 1, at + 1, &format!(" {member},")),
                    None => splice(&self.text, last.value.end, last.value.end, &format!(", {member}")),
                }
            }
        }
    }

    /// The text without one member of the object at `parents`.
    fn without(&self, parents: &[&str], index: usize) -> String {
        let Some(Node { kind: Kind::Object(members), start: object_start, .. }) = self.find(parents) else {
            return self.text.clone();
        };
        let spans: Vec<(usize, usize)> = members.iter().map(|member| (member.start, member.value.end)).collect();
        self.cut(*object_start, &spans, index)
    }

    /// The text without one of the spans (a member, or an array item) that sit inside a container starting at
    /// `container_start`, with its comma and, when it has a line to itself, its line.
    fn cut(&self, container_start: usize, spans: &[(usize, usize)], index: usize) -> String {
        let (start, end) = spans[index];
        let comma = self.comma_after(end);
        let after = comma.map_or(end, |at| at + 1);
        let line_start = self.text[..start].rfind('\n').map_or(0, |newline| newline + 1);
        let alone_before =
            self.text[line_start..start].trim_matches([' ', '\t']).is_empty() && line_start > container_start;
        let own_line_end = self.line_end_if_quiet(after);
        let previous_comma = || {
            let (_, previous_end) = spans.get(index.checked_sub(1)?)?;
            self.comma_after(*previous_end)
        };
        if let (true, Some(line_end)) = (alone_before, own_line_end) {
            let line_end = if self.text[line_end..].starts_with("\r\n") {
                line_end + 2
            } else {
                (line_end + 1).min(self.text.len())
            };
            let drop_previous = if comma.is_none() { previous_comma() } else { None };
            return match drop_previous {
                Some(at) => format!("{}{}{}", &self.text[..at], &self.text[at + 1..line_start], &self.text[line_end..]),
                None => splice(&self.text, line_start, line_end, ""),
            };
        }
        match comma {
            Some(at) => {
                let gap = self.text[at + 1..].len() - self.text[at + 1..].trim_start_matches([' ', '\t']).len();
                splice(&self.text, start, at + 1 + gap, "")
            }
            None => match previous_comma() {
                Some(at) => splice(&self.text, at, end, ""),
                None => splice(&self.text, start, end, ""),
            },
        }
    }

    /// The comma that follows a value, past any whitespace or comments.
    fn comma_after(&self, from: usize) -> Option<usize> {
        let mut at = from;
        loop {
            let rest = &self.text[at..];
            let trimmed = rest.trim_start();
            at += rest.len() - trimmed.len();
            if trimmed.starts_with("//") {
                at += trimmed.find('\n').unwrap_or(trimmed.len());
            } else if trimmed.starts_with("/*") {
                at += trimmed.find("*/").map_or(trimmed.len(), |end| end + 2);
            } else {
                return trimmed.starts_with(',').then_some(at);
            }
        }
    }

    /// The end of the line that `from` is on, when only spaces and comments sit between: `Some(newline position)`.
    fn line_end_if_quiet(&self, from: usize) -> Option<usize> {
        let mut at = from;
        loop {
            let rest = &self.text[at..];
            let trimmed = rest.trim_start_matches([' ', '\t']);
            at += rest.len() - trimmed.len();
            if trimmed.is_empty() || trimmed.starts_with('\n') || trimmed.starts_with("\r\n") {
                return Some(at);
            } else if trimmed.starts_with("//") {
                at += trimmed.find(['\n', '\r']).unwrap_or(trimmed.len());
            } else if trimmed.starts_with("/*") {
                let end = trimmed.find("*/")? + 2;
                if trimmed[..end].contains('\n') {
                    return None;
                }
                at += end;
            } else {
                return None;
            }
        }
    }
}

fn splice(text: &str, from: usize, to: usize, with: &str) -> String {
    format!("{}{}{}", &text[..from], with, &text[to..])
}

/// A document's habits: how it breaks lines and how far it indents, so new text looks like the rest.
struct Layout {
    eol: &'static str,
    unit: String,
}

impl Layout {
    fn of(text: &str) -> Layout {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let unit = text
            .lines()
            .map(|line| line.chars().take_while(|c| *c == ' ' || *c == '\t').collect::<String>())
            .find(|lead| !lead.is_empty())
            .unwrap_or_else(|| "  ".to_string());
        Layout { eol, unit }
    }

    /// `value` as text, for a member whose line starts with `indent`. `compact` keeps it on one line.
    fn render(&self, value: &Value, indent: &str, compact: bool) -> String {
        match value {
            Value::Object(map) if map.is_empty() => "{}".to_string(),
            Value::Object(map) if compact => {
                let members: Vec<String> = map
                    .iter()
                    .map(|(key, value)| format!("{}: {}", quote(key), self.render(value, indent, true)))
                    .collect();
                format!("{{{}}}", members.join(", "))
            }
            Value::Object(map) => {
                let inner = format!("{indent}{}", self.unit);
                let members: Vec<String> = map
                    .iter()
                    .map(|(key, value)| format!("{inner}{}: {}", quote(key), self.render(value, &inner, false)))
                    .collect();
                format!("{{{eol}{}{eol}{indent}}}", members.join(&format!(",{}", self.eol)), eol = self.eol)
            }
            Value::Array(items) if items.iter().all(is_scalar) => {
                let items: Vec<String> = items.iter().map(|item| self.render(item, indent, true)).collect();
                format!("[{}]", items.join(", "))
            }
            Value::Array(items) => {
                let inner = format!("{indent}{}", self.unit);
                let items: Vec<String> =
                    items.iter().map(|item| format!("{inner}{}", self.render(item, &inner, compact))).collect();
                format!("[{eol}{}{eol}{indent}]", items.join(&format!(",{}", self.eol)), eol = self.eol)
            }
            scalar => serde_json::to_string(scalar).unwrap_or_default(),
        }
    }
}

fn is_scalar(value: &Value) -> bool {
    !matches!(value, Value::Object(_) | Value::Array(_))
}

fn quote(key: &str) -> String {
    serde_json::to_string(key).unwrap_or_default()
}

/// An array's text with its comments and trailing commas removed, so serde can read it.
fn strip_for_value(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                let mut escaped = false;
                for (_, c) in chars.by_ref() {
                    out.push(c);
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        break;
                    }
                }
            }
            '/' if text[at..].starts_with("//") => while chars.next_if(|(_, c)| *c != '\n').is_some() {},
            '/' if text[at..].starts_with("/*") => {
                chars.next();
                let mut last = ' ';
                for (_, c) in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            ',' => {
                let ahead = text[at + 1..].trim_start();
                if !(ahead.starts_with(']') || ahead.starts_with('}')) {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

struct Reader<'a> {
    text: &'a str,
    pos: usize,
    comments: bool,
}

impl Reader<'_> {
    fn fail(&self, what: &str) -> String {
        let before = &self.text[..self.pos.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().map_or(0, |row| row.chars().count()) + 1;
        format!("{what} at line {line}, column {column}")
    }

    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn skip_space(&mut self) -> Result<(), String> {
        loop {
            let rest = &self.text[self.pos..];
            let trimmed = rest.trim_start();
            self.pos += rest.len() - trimmed.len();
            if trimmed.starts_with("//") {
                self.comments = true;
                self.pos += trimmed.find('\n').unwrap_or(trimmed.len());
            } else if trimmed.starts_with("/*") {
                self.comments = true;
                match trimmed.find("*/") {
                    Some(end) => self.pos += end + 2,
                    None => return Err(self.fail("a comment that never ends")),
                }
            } else {
                return Ok(());
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Node, String> {
        if depth > MAX_DEPTH {
            return Err(self.fail("nesting that's too deep"));
        }
        let start = self.pos;
        let kind = match self.peek() {
            Some('{') => self.object(depth)?,
            Some('[') => self.array(depth)?,
            Some('"') => {
                self.string()?;
                Kind::Scalar
            }
            Some(_) => {
                self.scalar()?;
                Kind::Scalar
            }
            None => return Err(self.fail("the file ends too early")),
        };
        Ok(Node { start, end: self.pos, kind })
    }

    fn object(&mut self, depth: usize) -> Result<Kind, String> {
        self.pos += 1;
        let mut members: Vec<Member> = Vec::new();
        loop {
            self.skip_space()?;
            match self.peek() {
                Some('}') => {
                    self.pos += 1;
                    return Ok(Kind::Object(members));
                }
                Some('"') => {}
                _ => return Err(self.fail("expected a key")),
            }
            let start = self.pos;
            let key = self.string()?;
            self.skip_space()?;
            if self.peek() != Some(':') {
                return Err(self.fail("expected a colon"));
            }
            self.pos += 1;
            self.skip_space()?;
            let value = self.value(depth + 1)?;
            members.push(Member { key, start, value });
            self.skip_space()?;
            match self.peek() {
                Some(',') => self.pos += 1,
                Some('}') => {}
                _ => return Err(self.fail("expected a comma or a closing brace")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Kind, String> {
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            self.skip_space()?;
            if self.peek() == Some(']') {
                self.pos += 1;
                return Ok(Kind::Array(items));
            }
            items.push(self.value(depth + 1)?);
            self.skip_space()?;
            match self.peek() {
                Some(',') => self.pos += 1,
                Some(']') => {}
                _ => return Err(self.fail("expected a comma or a closing bracket")),
            }
        }
    }

    /// Reads a string and returns its text with the escapes resolved.
    fn string(&mut self) -> Result<String, String> {
        let start = self.pos;
        let mut escaped = false;
        for (offset, c) in self.text[start + 1..].char_indices() {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                let end = start + 1 + offset + 1;
                self.pos = end;
                return serde_json::from_str(&self.text[start..end]).map_err(|_| self.fail("a bad string"));
            } else if c == '\n' {
                break;
            }
        }
        self.pos = start;
        Err(self.fail("a string that never ends"))
    }

    fn scalar(&mut self) -> Result<(), String> {
        let rest = &self.text[self.pos..];
        let len =
            rest.find(|c: char| c.is_whitespace() || matches!(c, ',' | ']' | '}' | '/' | ':')).unwrap_or(rest.len());
        match serde_json::from_str::<Value>(&rest[..len]) {
            Ok(Value::Object(_) | Value::Array(_) | Value::String(_)) | Err(_) => {
                Err(self.fail("an unexpected character"))
            }
            Ok(_) => {
                self.pos += len;
                Ok(())
            }
        }
    }
}
