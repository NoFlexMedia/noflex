// SPDX-License-Identifier: AGPL-3.0-only
//
// One response tree, written as Subsonic's XML or its JSON. Subsonic's JSON
// is its XML read mechanically: attributes become fields, a child element
// an object, repeated children an array, and an element's text `value`.
// A list is always an array in JSON, even of one or none, as OpenSubsonic
// asks and apps' decoders expect.

use serde_json::{Map, Value as Json};

/// The protocol version answered: 1.16.1, the last Subsonic release.
pub const API_VERSION: &str = "1.16.1";
pub const SERVER_TYPE: &str = "noflex";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const XMLNS: &str = "http://subsonic.org/restapi";

/// An attribute's value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Str(v.to_owned())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Str(v)
    }
}
impl From<&String> for Value {
    fn from(v: &String) -> Self {
        Value::Str(v.clone())
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}
macro_rules! int_value {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(v: $t) -> Self {
                Value::Int(i64::from(v))
            }
        }
    )*};
}
int_value!(u8, u16, u32, i32, i64);
impl From<u64> for Value {
    fn from(v: u64) -> Self {
        Value::Int(i64::try_from(v).unwrap_or(i64::MAX))
    }
}

impl Value {
    fn xml(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => f.to_string(),
            Value::Bool(b) => b.to_string(),
        }
    }

    fn json(&self) -> Json {
        match self {
            Value::Str(s) => Json::String(s.clone()),
            Value::Int(i) => Json::from(*i),
            Value::Float(f) => serde_json::Number::from_f64(*f).map_or(Json::Null, Json::Number),
            Value::Bool(b) => Json::Bool(*b),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Elem {
    /// One child element; an object in JSON.
    One(Node),
    /// Repeated children of one name; an array of objects in JSON.
    Many(&'static str, Vec<Node>),
    /// Repeated text elements of one name; an array of values in JSON.
    Values(&'static str, Vec<Value>),
    /// One text element; a plain value in JSON.
    Text(&'static str, String),
}

/// An element: its attributes in order, its children, and its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: &'static str,
    attrs: Vec<(&'static str, Value)>,
    elems: Vec<Elem>,
    text: Option<String>,
}

impl Node {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            attrs: Vec::new(),
            elems: Vec::new(),
            text: None,
        }
    }

    pub fn attr(mut self, key: &'static str, value: impl Into<Value>) -> Self {
        self.attrs.push((key, value.into()));
        self
    }

    /// The attribute only when there's a value.
    pub fn opt<V: Into<Value>>(self, key: &'static str, value: Option<V>) -> Self {
        match value {
            Some(value) => self.attr(key, value),
            None => self,
        }
    }

    pub fn child(mut self, node: Node) -> Self {
        self.elems.push(Elem::One(node));
        self
    }

    /// `nodes`, each named `name`, as a list.
    pub fn list(mut self, name: &'static str, nodes: Vec<Node>) -> Self {
        self.elems.push(Elem::Many(name, nodes));
        self
    }

    /// Repeated `<name>value</name>`; an array of plain values in JSON.
    pub fn values(mut self, name: &'static str, values: Vec<Value>) -> Self {
        self.elems.push(Elem::Values(name, values));
        self
    }

    /// `<name>text</name>`; a plain string field in JSON.
    pub fn text_child(mut self, name: &'static str, text: Option<String>) -> Self {
        if let Some(text) = text {
            self.elems.push(Elem::Text(name, text));
        }
        self
    }

    /// The element's own text; `value` in JSON.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// The attribute `key`, for tests and for callers peeking at what
    /// they built.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    fn write_xml(&self, out: &mut String, extra: &[(&str, &str)]) {
        out.push('<');
        out.push_str(self.name);
        for (key, value) in extra {
            push_attr(out, key, value);
        }
        for (key, value) in &self.attrs {
            push_attr(out, key, &value.xml());
        }
        let empty = self.text.is_none()
            && self.elems.iter().all(|elem| match elem {
                Elem::Many(_, nodes) => nodes.is_empty(),
                Elem::Values(_, values) => values.is_empty(),
                _ => false,
            });
        if empty {
            out.push_str("/>");
            return;
        }
        out.push('>');
        if let Some(text) = &self.text {
            escape_into(out, text);
        }
        for elem in &self.elems {
            match elem {
                Elem::One(node) => node.write_xml(out, &[]),
                Elem::Many(_, nodes) => nodes.iter().for_each(|node| node.write_xml(out, &[])),
                Elem::Values(name, values) => {
                    for value in values {
                        push_text_element(out, name, &value.xml());
                    }
                }
                Elem::Text(name, text) => push_text_element(out, name, text),
            }
        }
        out.push_str("</");
        out.push_str(self.name);
        out.push('>');
    }

    fn to_json(&self) -> Json {
        let mut map = Map::new();
        for (key, value) in &self.attrs {
            map.insert((*key).to_owned(), value.json());
        }
        for elem in &self.elems {
            match elem {
                Elem::One(node) => {
                    map.insert(node.name.to_owned(), node.to_json());
                }
                Elem::Many(name, nodes) => {
                    map.insert(
                        (*name).to_owned(),
                        Json::Array(nodes.iter().map(Node::to_json).collect()),
                    );
                }
                Elem::Values(name, values) => {
                    map.insert(
                        (*name).to_owned(),
                        Json::Array(values.iter().map(Value::json).collect()),
                    );
                }
                Elem::Text(name, text) => {
                    map.insert((*name).to_owned(), Json::String(text.clone()));
                }
            }
        }
        if let Some(text) = &self.text {
            map.insert("value".to_owned(), Json::String(text.clone()));
        }
        Json::Object(map)
    }
}

fn push_attr(out: &mut String, key: &str, value: &str) {
    out.push(' ');
    out.push_str(key);
    out.push_str("=\"");
    escape_into(out, value);
    out.push('"');
}

fn push_text_element(out: &mut String, name: &str, text: &str) {
    out.push('<');
    out.push_str(name);
    out.push('>');
    escape_into(out, text);
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            // XML 1.0 can't carry other control characters at all.
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
}

/// How an answer is written, from `f` (and `callback` for JSONP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Format {
    Xml,
    Json,
    Jsonp(String),
}

/// What [`write`] serves an answer as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentType {
    Xml,
    Json,
    Javascript,
}

/// Whether `name` can be called as a JSONP callback without becoming
/// script of the caller's choosing: a dotted path of identifiers.
pub fn valid_callback(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.split('.').all(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        })
}

/// The `subsonic-response` around `payload`: `ok` with the payload (none for
/// an empty answer), or `failed` with an `error` node.
pub fn envelope(ok: bool, payload: Option<Node>) -> Node {
    let root = Node::new("subsonic-response")
        .attr("status", if ok { "ok" } else { "failed" })
        .attr("version", API_VERSION)
        .attr("type", SERVER_TYPE)
        .attr("serverVersion", SERVER_VERSION)
        .attr("openSubsonic", true);
    match payload {
        Some(payload) => root.child(payload),
        None => root,
    }
}

/// `root` in `format`.
pub fn write(format: &Format, root: &Node) -> (ContentType, Vec<u8>) {
    match format {
        Format::Xml => {
            let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
            root.write_xml(&mut out, &[("xmlns", XMLNS)]);
            (ContentType::Xml, out.into_bytes())
        }
        Format::Json => (ContentType::Json, json_bytes(root)),
        Format::Jsonp(callback) => {
            let mut out = callback.clone().into_bytes();
            out.push(b'(');
            out.extend(json_bytes(root));
            out.extend_from_slice(b");");
            (ContentType::Javascript, out)
        }
    }
}

fn json_bytes(root: &Node) -> Vec<u8> {
    let mut map = Map::new();
    map.insert(root.name.to_owned(), root.to_json());
    serde_json::to_vec(&Json::Object(map)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Node {
        envelope(
            true,
            Some(
                Node::new("album")
                    .attr("id", "a1")
                    .attr("songCount", 2u32)
                    .attr("isCompilation", false)
                    .opt::<i32>("year", None)
                    .values("releaseTypes", vec!["Album".into()])
                    .list(
                        "genres",
                        vec![Node::new("genres").attr("name", "Rock & Roll")],
                    )
                    .list("song", vec![])
                    .text_child("notes", Some("<b>".into())),
            ),
        )
    }

    #[test]
    fn xml_escapes_and_repeats_lists() {
        let (kind, bytes) = write(&Format::Xml, &sample());
        assert_eq!(kind, ContentType::Xml);
        let xml = String::from_utf8(bytes).unwrap();
        assert!(xml.starts_with(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><subsonic-response xmlns=\"http://subsonic.org/restapi\" status=\"ok\" version=\"1.16.1\" type=\"noflex\""
        ));
        assert!(xml.contains("openSubsonic=\"true\""));
        assert!(xml.contains(
            "<album id=\"a1\" songCount=\"2\" isCompilation=\"false\"><releaseTypes>Album</releaseTypes><genres name=\"Rock &amp; Roll\"/><notes>&lt;b&gt;</notes></album>"
        ));
    }

    #[test]
    fn json_types_values_and_keeps_empty_lists_as_arrays() {
        let (kind, bytes) = write(&Format::Json, &sample());
        assert_eq!(kind, ContentType::Json);
        let json: Json = serde_json::from_slice(&bytes).unwrap();
        let response = &json["subsonic-response"];
        assert_eq!(response["status"], "ok");
        assert_eq!(response["openSubsonic"], true);
        assert!(response.get("xmlns").is_none());
        let album = &response["album"];
        assert_eq!(album["songCount"], 2);
        assert_eq!(album["isCompilation"], false);
        assert!(album.get("year").is_none());
        assert_eq!(album["releaseTypes"], serde_json::json!(["Album"]));
        assert_eq!(
            album["genres"],
            serde_json::json!([{"name": "Rock & Roll"}])
        );
        assert_eq!(album["song"], serde_json::json!([]));
        assert_eq!(album["notes"], "<b>");
    }

    #[test]
    fn element_text_is_value_in_json() {
        let node = envelope(
            true,
            Some(Node::new("lyrics").attr("artist", "A").text("la\nla")),
        );
        let json: Json = serde_json::from_slice(&write(&Format::Json, &node).1).unwrap();
        assert_eq!(json["subsonic-response"]["lyrics"]["value"], "la\nla");
        let xml = String::from_utf8(write(&Format::Xml, &node).1).unwrap();
        assert!(xml.contains("<lyrics artist=\"A\">la&#10;la</lyrics>"));
    }

    #[test]
    fn jsonp_wraps_json_and_callbacks_are_identifiers() {
        let (kind, bytes) = write(&Format::Jsonp("app.cb".into()), &envelope(true, None));
        assert_eq!(kind, ContentType::Javascript);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("app.cb({\"subsonic-response\":{"));
        assert!(text.ends_with("});"));
        assert!(valid_callback("jQuery_123.$cb"));
        for bad in ["", "a(b)", "alert(1);x", "1abc", "a..b", "a b"] {
            assert!(!valid_callback(bad), "{bad}");
        }
    }
}
