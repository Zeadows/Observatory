//! An ordered JSON value that reads like JavaScript's `JSON.parse` and writes like
//! `JSON.stringify(value, null, 2)`, so a chat file written by LOCAL comes back out byte for byte.
//!
//! `serde_json::Value` is not enough here: without its `preserve_order` feature (which would add
//! a crate to the build) it sorts object keys, and it prints some numbers differently from
//! JavaScript (`1500.0` against `1500`, `1e21` against `1e+21`).

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::Number;
use std::collections::{BTreeMap, HashMap};
use std::fmt;

/// Any JSON value. Objects keep their keys in JavaScript's order (see [`JsonObject`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum JsonValue {
    #[default]
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<JsonValue>),
    Object(JsonObject),
}

/// A JSON object whose keys stay in the order a JavaScript object would keep them: keys that
/// look like array indexes (`"0"`, `"42"`) first in numeric order, then every other key in the
/// order it was first added. Replacing a value keeps its key where it was.
///
/// Security review 2026-12-09: lookups and inserts are O(1) amortised (O(log n) for array-index
/// keys), so a hostile file with a million keys in one object parses in linear time. The two
/// kinds of key live apart, which is exactly JavaScript's order: index keys sorted by number,
/// then the other keys in the order they were added. Objects with few keys skip the hash map.
#[derive(Clone, Debug, Default)]
pub struct JsonObject {
    /// Array-index keys (`"0"`, `"42"`), by number, with their text.
    indexed: BTreeMap<u32, (String, JsonValue)>,
    /// Every other key, in the order it was first added.
    named: Vec<(String, JsonValue)>,
    /// Where each key of `named` is, once there are more than [`SMALL_OBJECT`] of them
    /// (empty below that: a short scan is cheaper).
    positions: HashMap<String, usize>,
}

/// Up to this many named keys an object is searched by a scan, without the hash map.
const SMALL_OBJECT: usize = 16;

impl PartialEq for JsonObject {
    fn eq(&self, other: &Self) -> bool {
        self.indexed == other.indexed && self.named == other.named
    }
}

impl JsonObject {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.indexed.len() + self.named.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Where `key` is in `named`.
    fn named_position(&self, key: &str) -> Option<usize> {
        if self.positions.is_empty() {
            self.named.iter().position(|(k, _)| k == key)
        } else {
            self.positions.get(key).copied()
        }
    }

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match array_index(key) {
            Some(n) => self.indexed.get(&n).map(|(_, v)| v),
            None => self.named_position(key).map(|i| &self.named[i].1),
        }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut JsonValue> {
        match array_index(key) {
            Some(n) => self.indexed.get_mut(&n).map(|(_, v)| v),
            None => self.named_position(key).map(move |i| &mut self.named[i].1),
        }
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Sets `key`, returning the old value if there was one. A new key goes where JavaScript
    /// would put it; an existing key keeps its place.
    pub fn insert(
        &mut self,
        key: impl Into<String>,
        value: impl Into<JsonValue>,
    ) -> Option<JsonValue> {
        let key = key.into();
        let value = value.into();
        if let Some(slot) = self.get_mut(&key) {
            return Some(std::mem::replace(slot, value));
        }
        if let Some(n) = array_index(&key) {
            self.indexed.insert(n, (key, value));
            return None;
        }
        if !self.positions.is_empty() {
            self.positions.insert(key.clone(), self.named.len());
        }
        self.named.push((key, value));
        if self.positions.is_empty() && self.named.len() > SMALL_OBJECT {
            self.reindex();
        }
        None
    }

    /// Rebuilds `positions` (empty for a small object).
    fn reindex(&mut self) {
        self.positions.clear();
        if self.named.len() > SMALL_OBJECT {
            self.positions.extend(
                self.named
                    .iter()
                    .enumerate()
                    .map(|(i, (k, _))| (k.clone(), i)),
            );
        }
    }

    pub fn remove(&mut self, key: &str) -> Option<JsonValue> {
        if let Some(n) = array_index(key) {
            return self.indexed.remove(&n).map(|(_, v)| v);
        }
        let at = self.named_position(key)?;
        let (_, v) = self.named.remove(at);
        if !self.positions.is_empty() {
            self.reindex();
        }
        Some(v)
    }

    /// The entries in file order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &JsonValue)> {
        self.indexed
            .values()
            .chain(self.named.iter())
            .map(|(k, v)| (k.as_str(), v))
    }

    /// The text `JSON.stringify(object, null, 2)` would produce.
    pub fn to_pretty_string(&self) -> String {
        let mut out = String::new();
        write_object(&mut out, self, 0);
        out
    }
}

/// The deepest nesting read. Low enough that reading can't run out of stack.
const MAX_DEPTH: usize = 256;

/// How deep the brackets in `text` go, those inside strings left out.
fn depth(text: &str) -> usize {
    let (mut now, mut most) = (0usize, 0);
    let (mut in_string, mut escaped) = (false, false);
    for b in text.bytes() {
        if in_string {
            (in_string, escaped) = (escaped || b != b'"', !escaped && b == b'\\');
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => {
                now += 1;
                most = most.max(now);
            }
            b']' | b'}' => now = now.saturating_sub(1),
            _ => {}
        }
    }
    most
}

/// JavaScript's "array index" keys: canonical decimal integers from 0 to 2^32 - 2.
fn array_index(key: &str) -> Option<u32> {
    let canonical = !key.is_empty()
        && key.len() <= 10
        && key.bytes().all(|b| b.is_ascii_digit())
        && (key == "0" || !key.starts_with('0'));
    if !canonical {
        return None;
    }
    let n: u64 = key.parse().ok()?;
    u32::try_from(n).ok().filter(|&n| n != u32::MAX)
}

impl JsonValue {
    /// Parses JSON text. Fails on anything `JSON.parse` would also refuse, and on more than
    /// [`MAX_DEPTH`] levels. serde_json stops at 127, but earlier versions saved a model's
    /// deeper tool arguments, and those chats must open.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        let mut reader = serde_json::Deserializer::from_str(text);
        if depth(text) <= MAX_DEPTH {
            reader.disable_recursion_limit();
        }
        let value = Self::deserialize(&mut reader)?;
        reader.end()?;
        Ok(value)
    }

    /// The text `JSON.stringify(value, null, 2)` would produce (no trailing newline).
    pub fn to_pretty_string(&self) -> String {
        let mut out = String::new();
        write_value(&mut out, self, 0);
        out
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(n) => n.as_u64(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) => n.as_f64(),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<JsonValue>> {
        match self {
            Self::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_array_mut(&mut self) -> Option<&mut Vec<JsonValue>> {
        match self {
            Self::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&JsonObject> {
        match self {
            Self::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_object_mut(&mut self) -> Option<&mut JsonObject> {
        match self {
            Self::Object(o) => Some(o),
            _ => None,
        }
    }

    /// Converts to a `serde_json::Value`. Note that its objects sort their keys.
    pub fn to_serde_json(&self) -> serde_json::Value {
        match self {
            Self::Null => serde_json::Value::Null,
            Self::Bool(b) => serde_json::Value::Bool(*b),
            Self::Number(n) => serde_json::Value::Number(n.clone()),
            Self::String(s) => serde_json::Value::String(s.clone()),
            Self::Array(a) => serde_json::Value::Array(a.iter().map(Self::to_serde_json).collect()),
            Self::Object(o) => serde_json::Value::Object(
                o.iter()
                    .map(|(k, v)| (k.to_owned(), v.to_serde_json()))
                    .collect(),
            ),
        }
    }
}

impl From<serde_json::Value> for JsonValue {
    fn from(value: serde_json::Value) -> Self {
        match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(b) => Self::Bool(b),
            serde_json::Value::Number(n) => Self::Number(n),
            serde_json::Value::String(s) => Self::String(s),
            serde_json::Value::Array(a) => Self::Array(a.into_iter().map(Self::from).collect()),
            serde_json::Value::Object(o) => {
                let mut out = JsonObject::new();
                for (k, v) in o {
                    out.insert(k, Self::from(v));
                }
                Self::Object(out)
            }
        }
    }
}

impl From<&str> for JsonValue {
    fn from(s: &str) -> Self {
        Self::String(s.to_owned())
    }
}

impl From<String> for JsonValue {
    fn from(s: String) -> Self {
        Self::String(s)
    }
}

impl From<bool> for JsonValue {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<u64> for JsonValue {
    fn from(n: u64) -> Self {
        Self::Number(n.into())
    }
}

impl From<i64> for JsonValue {
    fn from(n: i64) -> Self {
        Self::Number(n.into())
    }
}

/// Non-finite numbers become `null`, as `JSON.stringify` writes them.
impl From<f64> for JsonValue {
    fn from(n: f64) -> Self {
        Number::from_f64(n).map_or(Self::Null, Self::Number)
    }
}

impl From<Vec<JsonValue>> for JsonValue {
    fn from(a: Vec<JsonValue>) -> Self {
        Self::Array(a)
    }
}

impl From<JsonObject> for JsonValue {
    fn from(o: JsonObject) -> Self {
        Self::Object(o)
    }
}

impl<T: Into<JsonValue>> From<Option<T>> for JsonValue {
    fn from(v: Option<T>) -> Self {
        v.map_or(Self::Null, Into::into)
    }
}

// ---- Writing, exactly as JSON.stringify(value, null, 2) does ----

fn indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_value(out: &mut String, value: &JsonValue, depth: usize) {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Number(n) => write_number(out, n),
        JsonValue::String(s) => write_string(out, s),
        JsonValue::Array(items) if items.is_empty() => out.push_str("[]"),
        JsonValue::Array(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(",\n");
                }
                indent(out, depth + 1);
                write_value(out, item, depth + 1);
            }
            out.push('\n');
            indent(out, depth);
            out.push(']');
        }
        JsonValue::Object(obj) => write_object(out, obj, depth),
    }
}

fn write_object(out: &mut String, obj: &JsonObject, depth: usize) {
    if obj.is_empty() {
        out.push_str("{}");
        return;
    }
    out.push_str("{\n");
    for (i, (key, value)) in obj.iter().enumerate() {
        if i > 0 {
            out.push_str(",\n");
        }
        indent(out, depth + 1);
        write_string(out, key);
        out.push_str(": ");
        write_value(out, value, depth + 1);
    }
    out.push('\n');
    indent(out, depth);
    out.push('}');
}

fn write_number(out: &mut String, n: &Number) {
    if let Some(u) = n.as_u64() {
        out.push_str(&u.to_string());
    } else if let Some(i) = n.as_i64() {
        out.push_str(&i.to_string());
    } else {
        out.push_str(&js_number(n.as_f64().unwrap_or(f64::NAN)));
    }
}

/// JavaScript's `Number.prototype.toString()` for a double, which `JSON.stringify` uses:
/// shortest round-trip digits, plain notation from 1e-7 up to 1e21, `1e+21` style beyond.
pub(crate) fn js_number(x: f64) -> String {
    if !x.is_finite() {
        return "null".to_owned();
    }
    if x == 0.0 {
        return "0".to_owned(); // also -0
    }
    if x < 0.0 {
        return format!("-{}", js_number(-x));
    }
    // Rust's `{:e}` gives the same shortest round-trip digits, e.g. "1.25e-7".
    let sci = format!("{x:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp.parse::<i32>().unwrap_or(0) + 1;
    if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let sign = if e < 0 { '-' } else { '+' };
        if k == 1 {
            format!("{digits}e{sign}{}", e.abs())
        } else {
            format!("{}.{}e{sign}{}", &digits[..1], &digits[1..], e.abs())
        }
    }
}

/// JSON.stringify's string quoting: only `"`, `\` and control characters are escaped.
fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

// ---- Reading through serde_json's parser, keeping key order ----

impl<'de> Deserialize<'de> for JsonValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ValueVisitor)
    }
}

struct ValueVisitor;

impl<'de> Visitor<'de> for ValueVisitor {
    type Value = JsonValue;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<JsonValue, E> {
        Ok(JsonValue::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<JsonValue, E> {
        Ok(v.into())
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<JsonValue, E> {
        Ok(v.into())
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<JsonValue, E> {
        Ok(v.into())
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<JsonValue, E> {
        Ok(v.into())
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<JsonValue, E> {
        Ok(v.into())
    }

    fn visit_unit<E: de::Error>(self) -> Result<JsonValue, E> {
        Ok(JsonValue::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<JsonValue, E> {
        Ok(JsonValue::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<JsonValue, D::Error> {
        JsonValue::deserialize(d)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<JsonValue, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(JsonValue::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsonValue, A::Error> {
        // A repeated key keeps its first place and its last value, as in JSON.parse.
        let mut obj = JsonObject::new();
        while let Some(key) = map.next_key::<String>()? {
            let value: JsonValue = map.next_value()?;
            obj.insert(key, value);
        }
        Ok(JsonValue::Object(obj))
    }
}

impl Serialize for JsonValue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(b) => serializer.serialize_bool(*b),
            Self::Number(n) => n.serialize(serializer),
            Self::String(s) => serializer.serialize_str(s),
            Self::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Self::Object(obj) => obj.serialize(serializer),
        }
    }
}

impl Serialize for JsonObject {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (k, v) in self.iter() {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}
