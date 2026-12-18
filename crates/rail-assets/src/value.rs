//! One small data model for human-readable files.
//!
//! * `parse_ron` / `to_ron`: a RON subset (Rusty Object Notation) used for
//!   scene, prefab and project files. Supported: `Name(field: v, ...)`
//!   structs, `(a, b)` tuples, `Name(a, b)` tuple variants, `[..]` lists,
//!   `{ "k": v }` maps, `"strings"` with escapes, numbers, `true`/`false`,
//!   bare identifiers (`Flat`, `None`), `Some(x)`, `//` and `/* */` comments,
//!   trailing commas.
//! * `parse_json`: plain JSON into the same model (objects become maps).
//!
//! Parsing allocates; it runs at load time only.

use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Unit,
    Bool(bool),
    Num(f64),
    Str(String),
    /// Bare identifier, e.g. an enum variant without data (`Flat`, `None`).
    Ident(String),
    List(Vec<Value>),
    /// `(a, b)` or `Name(a, b)`.
    Tuple(Option<String>, Vec<Value>),
    /// `Name(field: v)` or `(field: v)`.
    Struct(Option<String>, Vec<(String, Value)>),
    /// `{ "key": v }` (RON) or a JSON object.
    Map(Vec<(String, Value)>),
}

/// Parse error with a 1-based line and column.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub line: usize,
    pub col: usize,
    pub msg: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.msg)
    }
}

impl Value {
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Value::Num(n) => Some(*n as f32),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Value::Num(n) if *n >= 0.0 && *n <= u32::MAX as f64 && n.fract() == 0.0 => Some(*n as u32),
            _ => None,
        }
    }
    pub fn as_usize(&self) -> Option<usize> {
        self.as_u32().map(|v| v as usize)
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_ident(&self) -> Option<&str> {
        match self {
            Value::Ident(s) => Some(s),
            _ => None,
        }
    }
    /// Elements of a list or (unnamed / named) tuple.
    pub fn items(&self) -> &[Value] {
        match self {
            Value::List(v) | Value::Tuple(_, v) => v,
            _ => &[],
        }
    }
    /// Field of a struct or map.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Struct(_, f) | Value::Map(f) => f.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn fields(&self) -> &[(String, Value)] {
        match self {
            Value::Struct(_, f) | Value::Map(f) => f,
            _ => &[],
        }
    }
    /// Struct / tuple / identifier name (`MeshInstance(..)` → "MeshInstance").
    pub fn name(&self) -> Option<&str> {
        match self {
            Value::Struct(n, _) | Value::Tuple(n, _) => n.as_deref(),
            Value::Ident(s) => Some(s),
            _ => None,
        }
    }
    /// `Some(x)` → x, `None` → None, anything else → itself.
    pub fn option(&self) -> Option<&Value> {
        match self {
            Value::Ident(s) if s == "None" => None,
            Value::Unit => None,
            Value::Tuple(Some(n), v) if n == "Some" && v.len() == 1 => Some(&v[0]),
            v => Some(v),
        }
    }
    /// Read `N` numbers from a tuple or list.
    pub fn floats<const N: usize>(&self) -> Option<[f32; N]> {
        let it = self.items();
        if it.len() != N {
            return None;
        }
        let mut out = [0.0; N];
        for (o, v) in out.iter_mut().zip(it) {
            *o = v.as_f32()?;
        }
        Some(out)
    }

    // Builders.
    pub fn st(name: &str, fields: Vec<(&str, Value)>) -> Value {
        Value::Struct(Some(name.to_string()), fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
    pub fn tup(vals: &[f32]) -> Value {
        Value::Tuple(None, vals.iter().map(|&v| Value::Num(v as f64)).collect())
    }
    pub fn num(v: impl Into<f64>) -> Value {
        Value::Num(v.into())
    }
    pub fn str(s: &str) -> Value {
        Value::Str(s.to_string())
    }
    pub fn ident(s: &str) -> Value {
        Value::Ident(s.to_string())
    }
    pub fn some(v: Value) -> Value {
        Value::Tuple(Some("Some".into()), vec![v])
    }
}

// ---------------------------------------------------------------- writer

/// Pretty-print as RON. Short values stay on one line.
pub fn to_ron(v: &Value) -> String {
    let mut s = String::new();
    write_value(&mut s, v, 0);
    s.push('\n');
    s
}

fn fmt_num(s: &mut String, n: f64) {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        let _ = write!(s, "{}", n as i64);
    } else {
        // Shortest round-trip representation of the f32 when it is one.
        let f = n as f32;
        if f as f64 == n {
            let _ = write!(s, "{f:?}");
        } else {
            let _ = write!(s, "{n:?}");
        }
    }
}

fn write_str(s: &mut String, t: &str) {
    s.push('"');
    for c in t.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\t' => s.push_str("\\t"),
            '\r' => s.push_str("\\r"),
            c => s.push(c),
        }
    }
    s.push('"');
}

fn inline_len(v: &Value) -> Option<usize> {
    // Length if it fits on one line (no nested multi-line containers).
    let mut s = String::new();
    write_inline(&mut s, v)?;
    Some(s.len())
}

fn write_inline(s: &mut String, v: &Value) -> Option<()> {
    match v {
        Value::Unit => s.push_str("()"),
        Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
        Value::Num(n) => fmt_num(s, *n),
        Value::Str(t) => write_str(s, t),
        Value::Ident(t) => s.push_str(t),
        Value::List(items) => {
            if items.len() > 16 {
                return None;
            }
            s.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    s.push_str(", ");
                }
                write_inline(s, it)?;
            }
            s.push(']');
        }
        Value::Tuple(name, items) => {
            if let Some(n) = name {
                s.push_str(n);
            }
            s.push('(');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    s.push_str(", ");
                }
                write_inline(s, it)?;
            }
            s.push(')');
        }
        Value::Struct(name, fields) => {
            if let Some(n) = name {
                s.push_str(n);
            }
            s.push('(');
            for (i, (k, it)) in fields.iter().enumerate() {
                if i > 0 {
                    s.push_str(", ");
                }
                s.push_str(k);
                s.push_str(": ");
                write_inline(s, it)?;
            }
            s.push(')');
        }
        Value::Map(fields) => {
            s.push('{');
            for (i, (k, it)) in fields.iter().enumerate() {
                if i > 0 {
                    s.push_str(", ");
                }
                write_str(s, k);
                s.push_str(": ");
                write_inline(s, it)?;
            }
            s.push('}');
        }
    }
    Some(())
}

fn indent(s: &mut String, n: usize) {
    for _ in 0..n {
        s.push_str("    ");
    }
}

fn write_value(s: &mut String, v: &Value, depth: usize) {
    if let Some(len) = inline_len(v) {
        if len + depth * 4 <= 100 {
            write_inline(s, v);
            return;
        }
    }
    match v {
        Value::List(items) | Value::Tuple(_, items) => {
            let (open, close) = if matches!(v, Value::List(_)) { ('[', ']') } else { ('(', ')') };
            if let Value::Tuple(Some(n), _) = v {
                s.push_str(n);
            }
            s.push(open);
            s.push('\n');
            for it in items {
                indent(s, depth + 1);
                write_value(s, it, depth + 1);
                s.push_str(",\n");
            }
            indent(s, depth);
            s.push(close);
        }
        Value::Struct(name, fields) => {
            if let Some(n) = name {
                s.push_str(n);
            }
            s.push_str("(\n");
            for (k, it) in fields {
                indent(s, depth + 1);
                s.push_str(k);
                s.push_str(": ");
                write_value(s, it, depth + 1);
                s.push_str(",\n");
            }
            indent(s, depth);
            s.push(')');
        }
        Value::Map(fields) => {
            s.push_str("{\n");
            for (k, it) in fields {
                indent(s, depth + 1);
                write_str(s, k);
                s.push_str(": ");
                write_value(s, it, depth + 1);
                s.push_str(",\n");
            }
            indent(s, depth);
            s.push('}');
        }
        _ => {
            write_inline(s, v);
        }
    }
}

// ---------------------------------------------------------------- parser

struct P<'a> {
    b: &'a [u8],
    i: usize,
    json: bool,
}

impl<'a> P<'a> {
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, ParseError> {
        let mut line = 1;
        let mut col = 1;
        for &c in &self.b[..self.i.min(self.b.len())] {
            if c == b'\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        Err(ParseError { line, col, msg: msg.into() })
    }

    fn ws(&mut self) -> Result<(), ParseError> {
        loop {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if !self.json && self.b[self.i..].starts_with(b"//") {
                while self.i < self.b.len() && self.b[self.i] != b'\n' {
                    self.i += 1;
                }
            } else if !self.json && self.b[self.i..].starts_with(b"/*") {
                match self.b[self.i + 2..].windows(2).position(|w| w == b"*/") {
                    Some(p) => self.i += p + 4,
                    None => return self.err("unterminated comment"),
                }
            } else {
                return Ok(());
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> Result<bool, ParseError> {
        self.ws()?;
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn expect(&mut self, c: u8) -> Result<(), ParseError> {
        if !self.eat(c)? {
            return self.err(format!("expected '{}'", c as char));
        }
        Ok(())
    }

    fn ident(&mut self) -> Option<String> {
        let st = self.i;
        while self.i < self.b.len() && (self.b[self.i].is_ascii_alphanumeric() || self.b[self.i] == b'_') {
            self.i += 1;
        }
        if st == self.i || self.b[st].is_ascii_digit() {
            self.i = st;
            return None;
        }
        Some(String::from_utf8_lossy(&self.b[st..self.i]).into_owned())
    }

    fn string(&mut self) -> Result<String, ParseError> {
        self.i += 1; // opening quote
        let mut out = Vec::new();
        loop {
            let Some(c) = self.peek() else { return self.err("unterminated string") };
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(e) = self.peek() else { return self.err("bad escape") };
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'0' => out.push(0),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'"' | b'\\' | b'/' => out.push(e),
                        b'u' => {
                            let cp = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&cp) && self.b[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                let lo = self.hex4()?;
                                0x10000 + ((cp - 0xD800) << 10) + (lo.wrapping_sub(0xDC00) & 0x3ff)
                            } else {
                                cp
                            };
                            let ch = char::from_u32(cp).unwrap_or('\u{fffd}');
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return self.err("unknown escape"),
                    }
                }
                c => out.push(c),
            }
        }
        String::from_utf8(out).or_else(|_| self.err("invalid UTF-8 in string"))
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        if self.i + 4 > self.b.len() {
            return self.err("bad \\u escape");
        }
        let s = std::str::from_utf8(&self.b[self.i..self.i + 4]).unwrap_or("");
        let v = u32::from_str_radix(s, 16).or_else(|_| self.err("bad \\u escape"))?;
        self.i += 4;
        Ok(v)
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        let st = self.i;
        while self.i < self.b.len() && matches!(self.b[self.i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E' | b'_' | b'x' | b'a'..=b'd' | b'f' | b'A'..=b'D' | b'F') {
            self.i += 1;
        }
        let t: String = String::from_utf8_lossy(&self.b[st..self.i]).replace('_', "");
        let (neg, body) = match t.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, t.strip_prefix('+').unwrap_or(&t)),
        };
        let v = if let Some(h) = body.strip_prefix("0x") {
            i64::from_str_radix(h, 16).map(|v| v as f64).ok()
        } else {
            body.parse::<f64>().ok()
        };
        match v {
            Some(v) => Ok(Value::Num(if neg { -v } else { v })),
            None => {
                self.i = st;
                self.err(format!("bad number '{t}'"))
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, ParseError> {
        if depth > 128 {
            return self.err("nesting too deep");
        }
        self.ws()?;
        match self.peek() {
            None => self.err("unexpected end of input"),
            Some(b'"') => Ok(Value::Str(self.string()?)),
            Some(b'[') => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    if self.eat(b']')? {
                        break;
                    }
                    v.push(self.value(depth + 1)?);
                    if !self.eat(b',')? {
                        self.expect(b']')?;
                        break;
                    }
                }
                Ok(Value::List(v))
            }
            Some(b'{') => {
                self.i += 1;
                let mut f = Vec::new();
                loop {
                    if self.eat(b'}')? {
                        break;
                    }
                    self.ws()?;
                    let k = match self.peek() {
                        Some(b'"') => self.string()?,
                        _ if !self.json => match self.ident() {
                            Some(k) => k,
                            None => return self.err("expected key"),
                        },
                        _ => return self.err("expected string key"),
                    };
                    self.expect(b':')?;
                    f.push((k, self.value(depth + 1)?));
                    if !self.eat(b',')? {
                        self.expect(b'}')?;
                        break;
                    }
                }
                Ok(Value::Map(f))
            }
            Some(b'(') if !self.json => self.paren(None, depth),
            Some(c) if c.is_ascii_digit() || c == b'-' || c == b'+' || c == b'.' => self.number(),
            Some(_) => {
                let Some(id) = self.ident() else { return self.err("unexpected character") };
                match id.as_str() {
                    "true" => return Ok(Value::Bool(true)),
                    "false" => return Ok(Value::Bool(false)),
                    "null" if self.json => return Ok(Value::Unit),
                    "inf" => return Ok(Value::Num(f64::INFINITY)),
                    "NaN" => return Ok(Value::Num(f64::NAN)),
                    _ if self.json => return self.err(format!("unexpected '{id}'")),
                    _ => {}
                }
                // `Name(` directly after the identifier (whitespace allowed).
                let save = self.i;
                self.ws()?;
                if self.peek() == Some(b'(') {
                    self.paren(Some(id), depth)
                } else {
                    self.i = save;
                    Ok(Value::Ident(id))
                }
            }
        }
    }

    /// After `(`: struct (`key: v`) or tuple.
    fn paren(&mut self, name: Option<String>, depth: usize) -> Result<Value, ParseError> {
        self.i += 1;
        if self.eat(b')')? {
            return Ok(match name {
                Some(n) => Value::Struct(Some(n), Vec::new()),
                None => Value::Unit,
            });
        }
        // Lookahead: identifier followed by ':' → struct.
        self.ws()?;
        let save = self.i;
        let is_struct = match self.ident() {
            Some(_) => {
                let r = self.eat(b':')?;
                // `a::b` paths are not supported; plain ':' marks a field.
                r && self.peek() != Some(b':')
            }
            None => false,
        };
        self.i = save;
        if is_struct {
            let mut f = Vec::new();
            loop {
                if self.eat(b')')? {
                    break;
                }
                self.ws()?;
                let Some(k) = self.ident() else { return self.err("expected field name") };
                self.expect(b':')?;
                f.push((k, self.value(depth + 1)?));
                if !self.eat(b',')? {
                    self.expect(b')')?;
                    break;
                }
            }
            Ok(Value::Struct(name, f))
        } else {
            let mut v = Vec::new();
            loop {
                if self.eat(b')')? {
                    break;
                }
                v.push(self.value(depth + 1)?);
                if !self.eat(b',')? {
                    self.expect(b')')?;
                    break;
                }
            }
            Ok(Value::Tuple(name, v))
        }
    }

    fn finish(mut self, v: Value) -> Result<Value, ParseError> {
        self.ws()?;
        if self.i != self.b.len() {
            return self.err("trailing characters");
        }
        Ok(v)
    }
}

/// Parse a RON-subset document.
pub fn parse_ron(src: &str) -> Result<Value, ParseError> {
    let mut p = P { b: src.as_bytes(), i: 0, json: false };
    let v = p.value(0)?;
    p.finish(v)
}

/// Parse a JSON document.
pub fn parse_json(src: &[u8]) -> Result<Value, ParseError> {
    let mut p = P { b: src, i: 0, json: true };
    let v = p.value(0)?;
    p.finish(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ron_round_trip() {
        let src = r#"
        // a scene
        Scene(
            name: "Test \"one\"",
            nodes: [
                Node(name: "a", kind: Node3D, pos: (1, 2.5, -3), parent: None),
                Node(name: "b", kind: MeshInstance(mesh: "crate", shading: Flat), parent: Some("a")),
            ],
            tags: {"k": [1, 2, 3,],},
            /* block */ empty: (),
            ok: true,
        )"#;
        let v = parse_ron(src).unwrap();
        assert_eq!(v.name(), Some("Scene"));
        assert_eq!(v.get("name").unwrap().as_str(), Some("Test \"one\""));
        let nodes = v.get("nodes").unwrap().items();
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].get("pos").unwrap().floats::<3>(), Some([1.0, 2.5, -3.0]));
        assert!(nodes[0].get("parent").unwrap().option().is_none());
        assert_eq!(nodes[1].get("parent").unwrap().option().unwrap().as_str(), Some("a"));
        assert_eq!(nodes[1].get("kind").unwrap().name(), Some("MeshInstance"));
        let text = to_ron(&v);
        assert_eq!(parse_ron(&text).unwrap(), v, "{text}");
    }

    #[test]
    fn floats_round_trip_exactly() {
        let vals = [0.1f32, -1.0e-7, 3.4028235e38, 1.0 / 3.0, 0.0, 12345.678];
        let v = Value::tup(&vals);
        let back = parse_ron(&to_ron(&v)).unwrap();
        for (a, b) in vals.iter().zip(back.items()) {
            assert_eq!(*a, b.as_f32().unwrap());
        }
    }

    #[test]
    fn errors_have_positions() {
        let e = parse_ron("Scene(\n  a: [1, 2\n)").unwrap_err();
        assert_eq!(e.line, 3);
        assert!(parse_ron("(a: 1) x").is_err());
        assert!(parse_ron("\"open").is_err());
    }

    #[test]
    fn json_parses() {
        let v = parse_json(br#"{"a": [1, 2.5e1, -3], "b": {"c": "x\u00e9\n"}, "d": null, "e": false}"#).unwrap();
        assert_eq!(v.get("a").unwrap().items()[1].as_f64(), Some(25.0));
        assert_eq!(v.get("b").unwrap().get("c").unwrap().as_str(), Some("xé\n"));
        assert_eq!(v.get("d"), Some(&Value::Unit));
        assert!(parse_json(b"{a: 1}").is_err());
    }
}
