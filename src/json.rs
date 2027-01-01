//! `to_json` and `from_json`.
//!
//! Structs are objects, `none` is null (or a missing field), a variant without values is its name,
//! and one with values is an object with one entry: `{"Large": 3}` or `{"Node": [1, 2]}`.

use crate::ir::Program;
use crate::runtime::{show_text, Value};
use crate::text::Text;
use crate::values::{Key, Map};
use std::fmt::Write;
use std::rc::Rc;

/// `Json` is the second enum of the prelude. Its values are written and read as they are.
pub const JSON: usize = 1;

/// The type that `from_json` should produce. Parts are positions in the list this is in, because
/// types can contain themselves.
#[derive(Clone)]
pub enum Shape {
    Int,
    Float,
    Bool,
    Str,
    Unit,
    /// Written as Base64.
    Bytes,
    Floats,
    List(usize),
    Opt(usize),
    Map(usize, usize),
    Struct(usize, Vec<usize>),
    Enum(usize, Vec<Vec<usize>>),
    Json,
    /// A type parameter of the function around it. `fill` replaces it.
    Param(usize),
}

impl Shape {
    /// The same shape in a list where its parts are `by` places further on.
    fn moved(&self, by: usize) -> Shape {
        match self {
            Shape::List(t) => Shape::List(t + by),
            Shape::Opt(t) => Shape::Opt(t + by),
            Shape::Map(k, v) => Shape::Map(k + by, v + by),
            Shape::Struct(id, fields) => Shape::Struct(*id, fields.iter().map(|t| t + by).collect()),
            Shape::Enum(id, variants) => {
                Shape::Enum(*id, variants.iter().map(|v| v.iter().map(|t| t + by).collect()).collect())
            }
            other => other.clone(),
        }
    }
}

/// Puts shapes in place of the type parameters in `shapes`.
pub fn fill(shapes: &[Shape], params: &[Rc<Vec<Shape>>]) -> Vec<Shape> {
    let mut out = shapes.to_vec();
    for at in 0..shapes.len() {
        if let Shape::Param(i) = shapes[at] {
            let by = out.len();
            out[at] = params[i][0].moved(by);
            out.extend(params[i].iter().map(|s| s.moved(by)));
        }
    }
    out
}

/// How deep values can be nested in a text.
const MAX_DEPTH: usize = 500;

/// The name of a field in JSON. A field called `in_` stands for `in`, which can't be a name in Fire.
pub fn json_name(name: &str) -> &str {
    match name.strip_suffix('_') {
        Some(word) if crate::lexer::KEYWORDS.contains(&word) => word,
        _ => name,
    }
}

// ---- writing ----

fn write_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => write!(out, "\\u{:04x}", c as u32).expect("writing to a string"),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A text as JSON.
pub fn quote(s: &str) -> String {
    let mut out = String::new();
    write_str(s, &mut out);
    out
}

fn write_all<'a, T: 'a>(
    ends: [char; 2],
    items: impl Iterator<Item = T>,
    out: &mut String,
    mut one: impl FnMut(T, &mut String) -> Result<(), String>,
) -> Result<(), String> {
    out.push(ends[0]);
    for (i, x) in items.enumerate() {
        if i > 0 {
            out.push(',');
        }
        one(x, out)?;
    }
    out.push(ends[1]);
    Ok(())
}

fn write_map(p: &Program, m: &Map, out: &mut String) -> Result<(), String> {
    write_all(['{', '}'], m.iter(), out, |(k, v), out| {
        match &k.0 {
            Value::Str(s) => write_str(s, out),
            k => write_str(&show_text(p, k), out),
        }
        out.push(':');
        write(p, &v, out)
    })
}

/// Fails for functions, and numbers that JSON doesn't have.
pub fn write(p: &Program, v: &Value, out: &mut String) -> Result<(), String> {
    match v {
        Value::Int(i) => write!(out, "{i}").expect("writing to a string"),
        Value::Float(f) if !f.is_finite() => return Err(format!("JSON has no way to write {f}")),
        Value::Float(f) => {
            let s = format!("{f:?}");
            out.push_str(s.strip_suffix(".0").unwrap_or(&s));
        }
        Value::Bool(b) => write!(out, "{b}").expect("writing to a string"),
        Value::Unit | Value::None => out.push_str("null"),
        Value::Str(s) => write_str(s, out),
        Value::Some(v) => write(p, v, out)?,
        Value::List(vs) => write_all(['[', ']'], vs.iter(), out, |v, out| write(p, v, out))?,
        Value::Ints(_) | Value::Reals(_) | Value::Bools(_) | Value::Rows(_) => {
            write_all(['[', ']'], v.items(), out, |v, out| write(p, &v, out))?;
        }
        Value::Map(m) => write_map(p, m, out)?,
        Value::Struct(id, fields) => {
            let names = &p.structs[*id as usize].1;
            let set = names.iter().zip(fields.iter()).filter(|(_, v)| !matches!(v, Value::None));
            write_all(['{', '}'], set, out, |(n, v), out| {
                write_str(json_name(n), out);
                out.push(':');
                write(p, v, out)
            })?;
        }
        Value::Variant(_, id, parts) if *id as usize == JSON => match parts.first() {
            Some(v) => write(p, v, out)?,
            None => out.push_str("null"),
        },
        Value::Variant(i, id, parts) => {
            let name = &p.enums[*id as usize].1[*i as usize];
            if parts.is_empty() {
                write_str(name, out);
                return Ok(());
            }
            out.push('{');
            write_str(name, out);
            out.push(':');
            match &**parts {
                [v] => write(p, v, out)?,
                vs => write_all(['[', ']'], vs.iter(), out, |v, out| write(p, v, out))?,
            }
            out.push('}');
        }
        Value::Fn(_) => return Err("a function can't be turned into JSON".to_string()),
        Value::Bytes(b) => write_str(&crate::bytes::to_base64(b), out),
        Value::Floats(f) => write_all(['[', ']'], f.iter(), out, |f, out| write(p, &Value::Float(*f), out))?,
    }
    Ok(())
}

// ---- reading ----

/// Any JSON.
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Json>),
    /// In the order of the text. The last one counts when a name is there twice.
    Map(Vec<(String, Json)>),
}

impl Json {
    /// A field of an object.
    pub fn get(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Map(fields) => fields.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The text of this JSON, on one line.
    pub fn show(&self) -> String {
        match self {
            Json::Null => "null".to_string(),
            Json::Bool(b) => b.to_string(),
            Json::Int(i) => i.to_string(),
            Json::Float(f) => format!("{f:?}"),
            Json::Str(s) => quote(s),
            Json::List(items) => format!("[{}]", items.iter().map(Json::show).collect::<Vec<_>>().join(",")),
            Json::Map(fields) => {
                let fields: Vec<_> = fields.iter().map(|(n, v)| format!("{}:{}", quote(n), v.show())).collect();
                format!("{{{}}}", fields.join(","))
            }
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Json::Null => "null",
            Json::Bool(_) => "a bool",
            Json::Int(_) | Json::Float(_) => "a number",
            Json::Str(_) => "a text",
            Json::List(_) => "a list",
            Json::Map(_) => "an object",
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    pos: usize,
}

impl Reader<'_> {
    fn fail<T>(&self, wanted: &str) -> Result<T, String> {
        let before = &self.text[..self.pos];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        let found = match self.text[self.pos..].chars().next() {
            Some(c) => format!("`{}`", c.escape_debug()),
            None => "the end".to_string(),
        };
        Err(format!("not valid JSON: expected {wanted}, found {found} at line {line}, column {column}"))
    }

    fn peek(&self) -> u8 {
        self.text.as_bytes().get(self.pos).copied().unwrap_or(0)
    }

    fn space(&mut self) {
        while matches!(self.peek(), b' ' | b'\n' | b'\r' | b'\t') {
            self.pos += 1;
        }
    }

    fn eat(&mut self, word: &str) -> bool {
        let hit = self.text[self.pos..].starts_with(word);
        if hit {
            self.pos += word.len();
        }
        hit
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err("this JSON is nested too deeply".to_string());
        }
        self.space();
        Ok(match self.peek() {
            b'"' => Json::Str(self.string()?),
            b'-' | b'0'..=b'9' => self.number()?,
            b'[' => {
                self.pos += 1;
                let mut out = Vec::new();
                self.space();
                while !self.eat("]") {
                    if !out.is_empty() && !self.eat(",") {
                        return self.fail("`,` or `]`");
                    }
                    out.push(self.value(depth + 1)?);
                    self.space();
                }
                Json::List(out)
            }
            b'{' => {
                self.pos += 1;
                let mut out = Vec::new();
                self.space();
                while !self.eat("}") {
                    if !out.is_empty() && !self.eat(",") {
                        return self.fail("`,` or `}`");
                    }
                    self.space();
                    if self.peek() != b'"' {
                        return self.fail("a name in double quotes");
                    }
                    let name = self.string()?;
                    self.space();
                    if !self.eat(":") {
                        return self.fail("`:`");
                    }
                    out.push((name, self.value(depth + 1)?));
                    self.space();
                }
                Json::Map(out)
            }
            _ if self.eat("true") => Json::Bool(true),
            _ if self.eat("false") => Json::Bool(false),
            _ if self.eat("null") => Json::Null,
            _ => return self.fail("a value"),
        })
    }

    fn digits(&mut self) -> Result<(), String> {
        if !self.peek().is_ascii_digit() {
            return self.fail("a digit");
        }
        while self.peek().is_ascii_digit() {
            self.pos += 1;
        }
        Ok(())
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        self.eat("-");
        if !self.eat("0") {
            self.digits()?;
        }
        let mut whole = true;
        if self.eat(".") {
            whole = false;
            self.digits()?;
        }
        if self.eat("e") || self.eat("E") {
            whole = false;
            let _ = self.eat("+") || self.eat("-");
            self.digits()?;
        }
        let text = &self.text[start..self.pos];
        if let (true, Ok(i)) = (whole, text.parse()) {
            return Ok(Json::Int(i));
        }
        Ok(Json::Float(text.parse().expect("a number in this form")))
    }

    fn hex(&mut self) -> Result<u32, String> {
        let digits = self.text.as_bytes().get(self.pos..self.pos + 4);
        match digits.filter(|d| d.iter().all(u8::is_ascii_hexdigit)) {
            Some(_) => {
                self.pos += 4;
                Ok(u32::from_str_radix(&self.text[self.pos - 4..self.pos], 16).expect("checked"))
            }
            None => self.fail("four hexadecimal digits"),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.pos..];
            let plain = rest.find(|c| c == '"' || c == '\\' || c < ' ').unwrap_or(rest.len());
            out.push_str(&rest[..plain]);
            self.pos += plain;
            if self.eat("\"") {
                return Ok(out);
            }
            if !self.eat("\\") {
                return self.fail("`\"`");
            }
            let c = self.peek();
            let plain = match c {
                b'"' | b'\\' | b'/' => c as char,
                b'n' => '\n',
                b't' => '\t',
                b'r' => '\r',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'u' => {
                    self.pos += 1;
                    let mut code = self.hex()?;
                    // Two halves make one character. A half on its own is replaced.
                    if (0xD800..0xDC00).contains(&code) && self.eat("\\u") {
                        let low = self.hex()?;
                        if (0xDC00..0xE000).contains(&low) {
                            code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                        } else {
                            self.pos -= 6;
                        }
                    }
                    out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                    continue;
                }
                _ => return self.fail("an escape such as `\\n`"),
            };
            out.push(plain);
            self.pos += 1;
        }
    }
}

/// Turns parsed JSON into a value of a type.
struct Builder<'a> {
    p: &'a Program,
    shapes: &'a [Shape],
    /// The way to the current value, like `.users[2].name`.
    path: String,
}

impl Builder<'_> {
    fn at(&self) -> String {
        match self.path.trim_start_matches('.') {
            "" => String::new(),
            path => format!(" at `{path}`"),
        }
    }

    fn wrong<T>(&self, wanted: &str, found: &Json) -> Result<T, String> {
        Err(format!("expected {wanted}, found {}{}", found.kind(), self.at()))
    }

    fn part(&mut self, shape: usize, j: Json, step: impl FnOnce(&mut String)) -> Result<Value, String> {
        let len = self.path.len();
        step(&mut self.path);
        let v = self.build(shape, j)?;
        self.path.truncate(len);
        Ok(v)
    }

    fn list(&mut self, shape: impl Fn(usize) -> usize, js: Vec<Json>) -> Result<Vec<Value>, String> {
        let one = |(i, j)| self.part(shape(i), j, |p| write!(p, "[{i}]").expect("writing to a string"));
        js.into_iter().enumerate().map(one).collect()
    }

    fn build(&mut self, shape: usize, j: Json) -> Result<Value, String> {
        let shapes = self.shapes;
        Ok(match (&shapes[shape], j) {
            (Shape::Int, Json::Int(i)) => Value::Int(i),
            // Some programs write whole numbers as `3.0`.
            (Shape::Int, Json::Float(f)) if f.fract() == 0.0 && f.abs() < 9e15 => Value::Int(f as i64),
            (Shape::Int, Json::Float(f)) => return Err(format!("{f} isn't an `int`{}", self.at())),
            (Shape::Int, j) => return self.wrong("a whole number", &j),
            (Shape::Float, Json::Int(i)) => Value::Float(i as f64),
            (Shape::Float, Json::Float(f)) => Value::Float(f),
            (Shape::Float, j) => return self.wrong("a number", &j),
            (Shape::Bool, Json::Bool(b)) => Value::Bool(b),
            (Shape::Bool, j) => return self.wrong("a bool", &j),
            (Shape::Str, Json::Str(s)) => Value::Str(Text::from(s)),
            (Shape::Str, j) => return self.wrong("a text", &j),
            (Shape::Bytes, Json::Str(s)) => match crate::bytes::from_base64(&s) {
                Some(b) => Value::Bytes(Rc::new(b)),
                None => return Err(format!("expected Base64{}", self.at())),
            },
            (Shape::Bytes, j) => return self.wrong("a text in Base64", &j),
            (Shape::Floats, Json::List(js)) => {
                let mut out = Vec::with_capacity(js.len());
                for (i, j) in js.into_iter().enumerate() {
                    match j {
                        Json::Int(n) => out.push(n as f64),
                        Json::Float(f) => out.push(f),
                        j => {
                            write!(self.path, "[{i}]").expect("writing to a string");
                            return self.wrong("a number", &j);
                        }
                    }
                }
                Value::Floats(Rc::new(out))
            }
            (Shape::Floats, j) => return self.wrong("a list", &j),
            (Shape::Unit, Json::Null) => Value::Unit,
            (Shape::Unit, j) => return self.wrong("null", &j),
            (Shape::Opt(_), Json::Null) => Value::None,
            (Shape::Opt(t), j) => Value::Some(Rc::new(self.build(*t, j)?)),
            (Shape::List(t), Json::List(js)) => Value::list(self.list(|_| *t, js)?),
            (Shape::List(_), j) => return self.wrong("a list", &j),
            (Shape::Map(k, v), Json::Map(js)) => {
                let mut out = Vec::with_capacity(js.len());
                for (name, j) in js {
                    let value = self.part(*v, j, |p| write!(p, "[{name:?}]").expect("writing to a string"))?;
                    let key = match (&shapes[*k], name.parse()) {
                        (Shape::Int, Ok(i)) => Value::Int(i),
                        (Shape::Int, _) => return Err(format!("the key {name:?} isn't an `int`{}", self.at())),
                        _ => Value::Str(Text::from(name)),
                    };
                    out.push((Key(key), value));
                }
                Value::Map(Rc::new(out.into_iter().collect()))
            }
            (Shape::Map(..), j) => return self.wrong("an object", &j),
            (Shape::Struct(id, fields), Json::Map(js)) => {
                let names = &self.p.structs[*id].1;
                let mut found: Vec<Option<Json>> = names.iter().map(|_| None).collect();
                for (name, j) in js {
                    if let Some(i) = names.iter().position(|n| json_name(n) == name) {
                        found[i] = Some(j);
                    }
                }
                let mut out = Vec::with_capacity(names.len());
                for ((j, t), name) in found.into_iter().zip(fields).zip(names) {
                    let name = json_name(name);
                    out.push(match j {
                        Some(j) => self.part(*t, j, |p| write!(p, ".{name}").expect("writing to a string"))?,
                        None if matches!(shapes[*t], Shape::Opt(_)) => Value::None,
                        None => return Err(format!("`{name}` is missing{}", self.at())),
                    });
                }
                Value::Struct(*id as u32, out.into_iter().collect())
            }
            (Shape::Struct(..), j) => return self.wrong("an object", &j),
            (Shape::Enum(id, variants), j) => {
                let (name, value) = match j {
                    Json::Str(s) => (s, None),
                    Json::Map(mut js) if js.len() == 1 => {
                        let (name, j) = js.remove(0);
                        (name, Some(j))
                    }
                    j => return self.wrong("the name of a variant", &j),
                };
                let (type_name, names) = &self.p.enums[*id];
                let Some(i) = names.iter().position(|n| *n == name) else {
                    return Err(format!("`{type_name}` has no variant {name:?}{}", self.at()));
                };
                let types = &variants[i];
                let step = |p: &mut String| write!(p, ".{name}").expect("writing to a string");
                let parts = match (types.len(), value) {
                    (0, None) => vec![],
                    (1, Some(j)) => vec![self.part(types[0], j, step)?],
                    (n, Some(Json::List(js))) if n == js.len() => self.list(|i| types[i], js)?,
                    (n, _) => return Err(format!("`{name}` needs {n} values{}", self.at())),
                };
                Value::Variant(i as u16, *id as u32, parts.into_iter().collect())
            }
            (Shape::Json, j) => self.raw(j),
            (Shape::Param(_), _) => unreachable!("filled in before reading"),
        })
    }

    /// A value of the prelude's `Json`.
    fn raw(&self, j: Json) -> Value {
        let (i, v) = match j {
            Json::Null => return Value::Variant(0, JSON as u32, std::iter::empty().collect()),
            Json::Bool(b) => (1, Value::Bool(b)),
            Json::Int(i) => (2, Value::Float(i as f64)),
            Json::Float(f) => (2, Value::Float(f)),
            Json::Str(s) => (3, Value::Str(Text::from(s))),
            Json::List(js) => (4, Value::List(Rc::new(js.into_iter().map(|j| self.raw(j)).collect()))),
            Json::Map(js) => {
                let items = js.into_iter().map(|(k, j)| (Key(Value::Str(Text::from(k))), self.raw(j)));
                (5, Value::Map(Rc::new(items.collect())))
            }
        };
        Value::Variant(i, JSON as u32, std::iter::once(v).collect())
    }
}

pub fn parse(text: &str) -> Result<Json, String> {
    let mut r = Reader { text: text.trim_start_matches('\u{feff}'), pos: 0 };
    let j = r.value(0)?;
    r.space();
    if r.pos < r.text.len() {
        return r.fail("the end");
    }
    Ok(j)
}

/// Reads a value of the first shape in `shapes`.
pub fn read(p: &Program, shapes: &[Shape], text: &str) -> Result<Value, String> {
    read_part(p, shapes, 0, text)
}

/// Reads a value of any shape in `shapes`.
pub fn read_part(p: &Program, shapes: &[Shape], shape: usize, text: &str) -> Result<Value, String> {
    Builder { p, shapes, path: String::new() }.build(shape, parse(text)?)
}
