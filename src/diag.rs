//! Source files, spans and error rendering.

/// Files with a lower number are part of Fire: the prelude and `ui`.
pub const BUILT_IN: u32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Span {
    pub src: u32,
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn to(self, other: Span) -> Span {
        Span { src: self.src, start: self.start, end: other.end.max(self.end) }
    }
}

#[derive(Debug, Clone)]
pub struct Diag {
    pub msg: String,
    pub span: Span,
    pub help: Option<String>,
    /// The input ended too early. The REPL uses this to ask for another line.
    pub at_eof: bool,
}

impl Diag {
    pub fn new(span: Span, msg: impl Into<String>) -> Diag {
        Diag { msg: msg.into(), span, help: None, at_eof: false }
    }
    pub fn help(mut self, help: impl Into<String>) -> Diag {
        self.help = Some(help.into());
        self
    }
}

/// What to write in Fire, for things that other languages have.
pub fn habit(word: &str) -> Option<&'static str> {
    Some(match word {
        "null" | "nil" | "None" | "undefined" => "a value that may be missing has a type like `int?` and is `none` or `some(x)`",
        "Some" => "write `some(x)`, in lower case",
        "True" | "False" => "write `true` or `false`",
        "and" => "write `&&`",
        "or" => "write `||`",
        "not" => "write `!`",
        "elif" | "elsif" => "write `else if`",
        "as" => "convert with `x.to_float()`, `x.to_int()` or `str(x)`",
        "in" => "to look for something, write `list.contains(x)` or `map.has(key)`",
        "loop" => "write `while true { ... }`",
        "var" | "const" | "val" => "write `let x = 1`, or `let mut x = 1` if it changes",
        "def" | "func" | "function" => "write `fn name(a: int) -> int { ... }`",
        "impl" | "class" => "write a plain function: `x.area()` calls `fn area(x: Shape)`",
        "println" | "printf" | "echo" => "write `print(\"a: ${a}\")`",
        "len" => "write `x.len()`",
        "range" => "write `for i in 0..10 { ... }`",
        "min" | "max" => "write `[a, b].min()` or `[a, b].max()`, which gives an optional value",
        "try" | "catch" | "throw" | "raise" => "errors are values: return a `Result`, and use `match` or `?` on it",
        "async" | "await" => "calls simply wait; there is no `async`",
        "self" | "this" => "functions get everything as parameters: `fn area(shape: Shape) -> float`",
        "'" => "text uses double quotes",
        "#" => "a comment starts with `//`",
        "|" => "a function value is `x => x + 1`; two patterns need two `match` arms",
        "/*" => "a comment starts with `//` on every line",
        "**" => "multiply in a loop; there is no power operator",
        "++" => "write `x += 1`",
        "--" => "write `x -= 1`",
        "?:" => "write `if a { b } else { c }`",
        "{:" => "a map is written `[\"a\": 1]`, and an empty one `[:]`",
        "if let" => "write `match x { some(v) => ..., none => ... }` or `x ?? default`",
        "top let" => "variables live in functions; for a constant, write `fn limit() -> int { 10 }`",
        "=> if" => "`match` arms have no conditions; use `if` inside the arm",
        "0.." => "a range only works in `for`; a list of numbers can be built with `push`",
        "{ .." => "the old value comes first: `User { ..old, age: 3 }`",
        "(," => "there are no tuples; use a `struct`",
        "assert," => "`assert` takes only a condition, and shows both sides when it fails",
        "a =" => "parameters have no default values",
        _ => return None,
    })
}

/// The same for the names of types.
pub fn type_habit(word: &str) -> Option<&'static str> {
    Some(match word {
        "string" | "String" | "text" => "text has the type `str`",
        "integer" | "Int" | "i32" | "i64" | "usize" | "number" => "whole numbers have the type `int`",
        "double" | "f32" | "f64" | "Float" => "numbers with a point have the type `float`",
        "boolean" | "Bool" => "the type is `bool`",
        "List" | "Vec" | "Array" | "list" => "a list has a type like `[int]`",
        "Map" | "HashMap" | "Dict" | "dict" => "a map has a type like `[str: int]`",
        "Option" | "Optional" => "a value that may be missing has a type like `int?`",
        "void" => "leave out `-> ...` when a function returns nothing",
        _ => return None,
    })
}

/// And for methods.
pub fn method_habit(word: &str) -> Option<&'static str> {
    Some(match word {
        "append" | "add" | "push_back" => "write `list.push(x)`, on a `let mut` list",
        "extend" | "concat" => "write `a + b`, or `a += b`",
        "length" | "size" | "count" => "write `x.len()`",
        "to_str" | "to_string" | "toString" => "write `str(x)` or `\"${x}\"`",
        "parse" => "write `parse_int(text)` or `parse_float(text)`, which give an optional value",
        "reduce" => "write `list.fold(start, (total, x) => ...)`",
        "sum" => "write `list.fold(0, (total, x) => total + x)`",
        "every" => "write `list.all(x => ...)`",
        "some" => "write `list.any(x => ...)`",
        "first" => "write `list[0]`, after checking `list.len()`",
        "last" => "write `list[list.len() - 1]`, after checking `list.len()`",
        "insert" | "set" | "put" => "write `map[key] = value`, or `list[i] = value`",
        "contains_key" | "containsKey" => "write `map.has(key)`",
        "clone" | "copy" => "assigning already copies: `let mut b = a`",
        "iter" | "into_iter" | "collect" => "lists have `map`, `filter` and `fold` themselves",
        "enumerate" => "write `for i, x in list { ... }`",
        "pow" => "write `x.pow(2.0)` on a float; multiply an `int` in a loop",
        "log" => "write `x.ln()`; divide by `base.ln()` for another base",
        "sinh" | "cosh" => "write it with `exp`: `(x.exp() - (-x).exp()) / 2.0`",
        _ => return None,
    })
}

pub type Res<T> = Result<T, Diag>;

struct Source {
    name: String,
    text: String,
}

#[derive(Default)]
pub struct Sources {
    files: Vec<Source>,
}

impl Sources {
    pub fn add(&mut self, name: &str, text: &str) -> u32 {
        let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        self.files.push(Source { name: name.to_string(), text });
        self.files.len() as u32 - 1
    }

    pub fn text(&self, id: u32) -> &str {
        &self.files[id as usize].text
    }

    /// `file:line:column` for the start of a span.
    pub fn location(&self, span: Span) -> String {
        let (line, col, _) = self.find(span);
        format!("{}:{}:{}", self.files[span.src as usize].name, line, col)
    }

    /// Line number, column (both from 1) and byte offset of the line start.
    fn find(&self, span: Span) -> (usize, usize, usize) {
        let text = self.text(span.src);
        let before = &text[..span.start as usize];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = before.matches('\n').count() + 1;
        (line, before[line_start..].chars().count() + 1, line_start)
    }

    pub fn render(&self, d: &Diag) -> String {
        let (line_no, _, line_start) = self.find(d.span);
        let text = self.text(d.span.src);
        let line = text[line_start..].lines().next().unwrap_or("");
        let start = d.span.start as usize;
        let end = (d.span.end as usize).clamp(start, line_start + line.len().max(start - line_start));
        // Keep tabs so that the carets line up.
        let pad: String =
            text[line_start..start].chars().map(|c| if c == '\t' { '\t' } else { ' ' }).collect();
        let carets = "^".repeat(text[start..end].chars().count().max(1));
        let num = line_no.to_string();
        let gap = " ".repeat(num.len());
        let mut out = format!(
            "error: {}\n{gap}--> {}\n{gap} |\n{num} | {line}\n{gap} | {pad}{carets}\n",
            d.msg,
            self.location(d.span)
        );
        if let Some(h) = &d.help {
            out.push_str(&format!("{gap} = help: {h}\n"));
        }
        out
    }
}
