//! Source files, spans and error rendering.

/// Files with a lower number are part of Fire: the prelude and the libraries.
pub const BUILT_IN: u32 = 14;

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
    /// Other mistakes in the same function.
    pub more: Vec<Diag>,
    /// A block inside the function has found this, and decided that it is worth telling.
    pub kept: bool,
}

impl Diag {
    pub fn new(span: Span, msg: impl Into<String>) -> Diag {
        Diag { msg: msg.into(), span, help: None, at_eof: false, more: Vec::new(), kept: false }
    }
    pub fn help(mut self, help: impl Into<String>) -> Diag {
        self.help = Some(help.into());
        self
    }
}

/// What to write in Fire, for things that other languages have.
pub fn habit(word: &str) -> Option<&'static str> {
    Some(match word {
        "null" | "nil" | "None" | "undefined" | "NULL" | "nullptr" => "a value that may be missing has a type like `int?` and is `none` or `some(x)`",
        "Some" => "write `some(x)`, in lower case",
        "True" | "False" => "write `true` or `false`",
        "Ok" | "Err" => "write `.Ok(x)` or `.Err(x)`, with the point",
        "and" => "write `&&`",
        "or" => "write `||`",
        "not" => "write `!`",
        "elif" | "elsif" => "write `else if`",
        "as" => "convert with `x.to_float()`, `x.to_int()` or `str(x)`",
        "in" => "to look for something, write `list.contains(x)` or `map.has(key)`",
        "loop" => "write `while true { ... }`",
        "var" | "const" | "val" => "write `let x = 1`, or `let mut x = 1` if it changes",
        "def" | "func" | "function" | "void" | "public" | "static" | "sub" | "proc" => "write `fn name(a: int) -> int { ... }`",
        "impl" | "class" => "write a plain function: `x.area()` calls `fn area(x: Shape)`",
        "println" | "printf" | "echo" | "puts" | "console" | "Console.log" | "fmt" | "System" | "cout" | "eprintln" => {
            "write `print(\"a: ${a}\")`"
        }
        "format" | "sprintf" | "f\"" => "every text can have values in it: `\"n is ${n}\"`",
        "x!" => "there are no macros; for output write `print(\"a: ${a}\")`",
        "Vec" => "a list is written `[1, 2]`, and an empty one `let mut xs: [int] = []`",
        "input" | "readline" | "prompt" | "scanf" => "write `Console.read_line()`, which gives an optional text, in a function with `needs { Console }`",
        "open" | "read_file" | "readFile" | "fs" => "write `Fs.read_text(path)` or `Fs.write_text(path, text)`, in a function with `needs { Fs }`",
        "fetch" | "requests" | "axios" => "write `Http.get(url)`, in a function with `needs { Http }`",
        "JSON" | "json" | "serde_json" => "write `to_json(x)`, or `let user: Result<User, str> = from_json(text)`",
        "Math" | "math" => "numbers have methods: `x.sqrt()`, `x.floor()`, `x.pow(2.0)`",
        "random" | "rand" => "write `Random.int(1, 6)`, in a function with `needs { Random }`",
        "datetime" | "Date" | "DateTime" => "write `import \"dates\"` and then `today()` or `now()`, in a function with `needs { Clock }`",
        "re" | "regex" | "Regex" | "RegExp" => "write `import \"patterns\"` and then `pattern(\"[0-9]+\").all_in(text)`",
        "deque" | "Deque" | "heapq" | "PriorityQueue" | "Queue" => "write `import \"collections\"` and then `let mut q = queue([1])`, `q = q.add(2)`, `q.first()`, `q = q.rest()`",
        "set" | "HashSet" | "frozenset" => "write `import \"collections\"` and then `set([1, 2])`",
        "Counter" => "write `import \"collections\"` and then `counts(list)`",
        "argparse" => "write `import \"terminal\"` and then `read_options(Env.args(), [\"quiet\"], [\"size\"])`",
        "time" | "performance" => "write `Clock.now_ms()`, in a function with `needs { Clock }`",
        "int" | "parseInt" | "Number" => "write `parse_int(text)`, which gives an optional value, or `x.to_int()` for a float",
        "float" | "parseFloat" => "write `x.to_float()` for an int, or `parse_float(text)`, which gives an optional value",
        "string" | "String" => "write `str(x)` or `\"${x}\"`",
        "sorted" => "write `list.sort()`, or `list.sort_by(x => x.age)`",
        "sum" => "write `list.fold(0, (total, x) => total + x)`",
        "enumerate" => "write `for i, x in list { ... }`",
        "zip" => "go over the positions: `for i in 0..a.len() { ... }`, or `import \"collections\"` and `both_with(a, b, (x, y) => ...)`",
        "exit" | "quit" => "return from `main`, or stop with an error: `panic(\"why\")`",
        "len" => "write `x.len()`",
        "range" => "write `for i in 0..10 { ... }`",
        "min" | "max" => "write `[a, b].min()` or `[a, b].max()`, which gives an optional value",
        "try" | "catch" | "throw" | "raise" => "errors are values: return a `Result`, and use `match` or `?` on it",
        "async" | "await" => "calls simply wait; there is no `async`",
        "self" | "this" => "functions get everything as parameters: `fn area(shape: Shape) -> float`",
        "'" => "text uses double quotes",
        "#" => "a comment starts with `//`",
        "|" => "a function value is `x => x + 1`; two patterns need two `match` arms",
        "//" => "`//` starts a comment; `7 / 2` is already `3`",
        "/*" => "a comment starts with `//` on every line",
        "**" => "multiply in a loop; there is no power operator",
        "++" => "write `x += 1`",
        "--" => "write `x -= 1`",
        "?:" => "write `if a { b } else { c }`",
        "{:" => "a map is written `[\"a\": 1]`, and an empty one `[:]`",
        "if let" => "write `match x { some(v) => ..., none => ... }` or `x ?? default`",
        "top let" => "variables live in functions; for a constant, write `fn limit() -> int { 10 }`",
        "=> if" => "`match` arms have no conditions; use `if` inside the arm",
        "lambda" => "write `x => x + 1`, or `(a, b) => a + b`",
        "pass" => "an empty block is `{ }`",
        "is" => "compare with `==` and `!=`; for an optional value there is `x.is_none()`",
        "===" | "if =" => "write `==`",
        "x: int =" => "fields have no default values; write a function that makes one: `fn new_user() -> User { ... }`",
        "[int; 2]" => "a list type has no length: write `[int]`",
        "[0; 5]" => "write `range(0, 5).map(i => 0)`",
        "x.0" => "there are no tuples: list items are `xs[0]`, and a map is `for key, value in map { ... }`, in the order of its keys",
        ".none" => "write `none` without the point, and `some(x)` for a value; `x == none` asks whether it is missing",
        "fn(x)" => "every parameter needs its type: `fn name(x: int)`",
        "do" => "write `while true { ... if done { break } }`",
        "!==" => "write `!=`",
        "`" => "text uses double quotes: `\"n is ${n}\"`",
        "::" => "write a point: `Shape.Circle(2.0)`",
        ":=" => "write `let x = 1`, or `let mut x = 1` if it changes",
        "x:" => "write `let x: int = 1`",
        "[:" => "write `xs.slice(0, 2)`, which leaves out the second position",
        "[for" => "write `xs.map(x => x * 2)`, or `xs.filter(x => x > 1)`",
        "f(a:" => "arguments have no names, only their order: `f(1, 2)`",
        "fn:" => "write `fn name(a: int) -> int { ... }`",
        "if:" => "blocks are written `if a { ... }`, without `:`",
        "for (" | "foreach" => "write `for i in 0..10 { ... }` or `for x in list { ... }`",
        "int[]" => "a list has a type like `[int]`",
        "int x:" => "the name comes first: `x: int`",
        "fn mut" => "parameters can't change; copy one with `let mut y = x`",
        "&" => "there are no references: write `str` or `[int]`, and return what a function changes. For a function of a library that changes `x`, write `mut x`",
        "0.. =>" => "a pattern is one value; for a range use `if x >= 0 && x <= 9 { ... } else { ... }`",
        "switch" | "case" | "default" => "write `match x { 1 => ..., 2 => ..., _ => ... }`",
        "unless" | "until" => "write `if !a { ... }` or `while !a { ... }`",
        "del" => "write `map.remove(key)`; a list without some items is `list.filter(x => ...)`",
        "extern" | "ffi" | "ctypes" | "dlopen" | "LoadLibrary" | "DllImport" | "cffi" | "libc" => {
            "a library in C is a service: `service C from \"c\" { fn abs(n: i32) -> i32 }`. `fire guide native` tells more"
        }
        "numpy" | "np" | "pandas" | "pd" => "write `import \"python\"`, and then `py_run` and `py_eval`. `fire guide python` tells more",
        "pub" | "export" => "leave it out: other files can use everything that isn't `private`",
        "use" | "from" | "include" | "using" | "require" | "package" | "mod" => "what comes with Fire needs no import; another file is `import \"shapes.fire\"`",
        "interface" | "trait" => "write a `struct` or `enum` for data, or a `service` for functions that can be replaced",
        "type" | "typedef" => "there are no other names for types; write a `struct` or `enum`",
        "0.." => "a range only works in `for`; a list of numbers is `range(0, 10)`",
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
        "List" | "Vec" | "Array" | "list" | "vector" | "slice" => "a list has a type like `[int]`",
        "Map" | "HashMap" | "Dict" | "dict" | "BTreeMap" | "Object" | "object" => "a map has a type like `[str: int]`",
        "Option" | "Optional" => "a value that may be missing has a type like `int?`",
        "Self" | "self" => "write the name of the type",
        "char" => "a character is a `str` of length 1",
        "Set" | "HashSet" | "set" => "write `import \"collections\"`, which has the type `Set<str>`; or use a map `[str: bool]` with `m.has(x)`",
        "Date" | "DateTime" | "datetime" => "write `import \"dates\"`, which has the types `Date` and `Moment`",
        "Queue" | "Deque" | "PriorityQueue" => "write `import \"collections\"`, which has the type `Queue<str>`",
        "Regex" | "RegExp" => "write `import \"patterns\"`, which has the type `Pattern`",
        "Any" | "any" | "unknown" => "write an `enum` with every kind of value",
        "Error" | "Exception" => "errors are usually text: `Result<int, str>`",
        "void" | "None" | "unit" => "leave out `-> ...` when a function returns nothing",
        _ => return None,
    })
}

/// Types of C, for a service from a library.
pub fn c_habit(word: &str) -> Option<&'static str> {
    Some(match word {
        "int" | "INT" | "LONG" | "BOOL" | "HRESULT" | "NTSTATUS" | "c_int" | "int32_t" => "write its size: `int` of C is `i32`, and `long long` is `i64`",
        "float" | "FLOAT" | "c_float" | "single" => "`float` of C is `f32`, and `double` is `f64`",
        "double" | "DOUBLE" | "c_double" => "`double` of C is `f64`",
        "long" | "c_long" => "`long` of C is `i32` on Windows and `i64` on other systems",
        "ulong" | "c_ulong" | "ULONG" => "`unsigned long` of C is `u32` on Windows and `u64` on other systems",
        "unsigned" | "uint" | "UINT" | "DWORD" | "uint32_t" | "c_uint" | "COLORREF" => "write `u32`",
        "usize" | "size_t" | "SIZE_T" | "uintptr_t" | "UINT_PTR" | "ULONG_PTR" | "WPARAM" | "uint64_t" | "ULONGLONG" | "DWORDLONG" => "write `u64`",
        "isize" | "ssize_t" | "intptr_t" | "LONG_PTR" | "INT_PTR" | "LPARAM" | "LRESULT" | "int64_t" | "LONGLONG" => "write `i64`",
        "short" | "SHORT" | "int16_t" | "c_short" => "write `i16`",
        "ushort" | "WORD" | "USHORT" | "ATOM" | "wchar_t" | "WCHAR" | "uint16_t" => "write `u16`",
        "byte" | "BYTE" | "UCHAR" | "uchar" | "uint8_t" => "write `u8`",
        "char" | "CHAR" | "int8_t" | "c_char" => "one `char` of C is an `i8`; a text (`char*`) is a `str`",
        "string" | "String" | "char_p" | "c_char_p" | "cstr" | "LPCSTR" | "PCSTR" | "LPSTR" => "a text (`char*`) is a `str`",
        "wstring" | "LPCWSTR" | "PCWSTR" | "LPWSTR" | "c_wchar_p" => "a text of 16-bit characters (`wchar_t*`) is a `wstr`",
        "ptr" | "pointer" | "Pointer" | "void" | "voidptr" | "c_void_p" | "LPVOID" | "PVOID" | "HANDLE" | "HWND" | "HDC" | "HINSTANCE" | "HMODULE" | "HMENU" | "HICON" | "HBITMAP" | "HBRUSH" | "HGDIOBJ" | "HKEY" => {
            "an address (`void*`) or a handle is a `Ptr`, or `Ptr?` if it can be NULL; a function that returns `void` has no `->`"
        }
        _ => return None,
    })
}

/// And for methods.
pub fn method_habit(word: &str) -> Option<&'static str> {
    Some(match word {
        "append" | "add" | "push_back" => "write `list.push(x)`, on a `let mut` list",
        "extend" | "concat" => "write `a + b`, or `a += b`",
        "is_empty" | "isEmpty" => "write `x.len() == 0`",
        "length" | "size" | "count" => "write `x.len()`",
        "to_str" | "to_string" | "toString" => "write `str(x)` or `\"${x}\"`",
        "parse" => "write `parse_int(text)` or `parse_float(text)`, which give an optional value",
        "reduce" | "inject" | "foldl" => "write `list.fold(start, (total, x) => ...)`",
        "sum" => "write `list.fold(0, (total, x) => total + x)`",
        "forEach" | "for_each" | "each" => "write `for x in list { ... }`",
        "includes" | "include" | "has_value" => "write `x.contains(y)`",
        "indexOf" | "index" | "index_of" | "findIndex" => "for a text write `text.find(part)`; in a list, look for it with `for i, x in list { ... }`",
        "toUpperCase" | "to_uppercase" | "to_upper" => "write `text.upper()`",
        "toLowerCase" | "to_lowercase" | "to_lower" => "write `text.lower()`",
        "strip" | "trim_end" | "trimEnd" | "rstrip" | "lstrip" => "write `text.trim()`, which works on both ends",
        "startsWith" | "startswith" => "write `text.starts_with(part)`",
        "endsWith" | "endswith" => "write `text.ends_with(part)`",
        "substring" | "substr" => "write `text.slice(from, to)`",
        "charAt" | "char_at" => "write `text.chars()[i]`",
        "splitlines" => "write `text.lines()`",
        "split_whitespace" => "write `text.split(\" \").filter(w => w != \"\")`",
        "replaceAll" => "write `text.replace(from, to)`",
        "padStart" | "ljust" | "rjust" | "padEnd" | "zfill" => "write `\" \".repeat(width - text.len()) + text`, or `import \"text\"` and `text.pad_left(width)`",
        "items" | "entries" => "write `for key, value in map { ... }`",
        "sorted" => "write `list.sort()`",
        "max_by" | "min_by" | "max_by_key" | "min_by_key" | "maxBy" | "minBy" => {
            "write `list.sort_by(x => -x.len())[0]` for the item with the largest `x.len()`, and without `-` for the smallest, after checking `list.len()`"
        }
        "reversed" | "rev" => "write `x.reverse()` on a list; for text, `text.chars().reverse().join(\"\")`",
        "zip" => "go over the positions: `for i in 0..a.len() { ... }`, or `import \"collections\"` and `both_with(a, b, (x, y) => ...)`",
        "flat" | "flatten" | "flat_map" | "flatMap" => "write `list.fold([], (all, x) => all + x)`",
        "unwrap" | "expect" | "unwrap_or" => "use `x ?? default`, or `match`",
        "toFixed" => "write `(x * 100.0).round() / 100.0`, or `import \"text\"` and `fixed(x, 2)` for a text",
        "groupBy" | "groupby" => "write `import \"collections\"` and `list.group_by(x => ...)`, which gives a map of lists",
        "uniq" | "dedup" | "distinct" => "write `import \"collections\"` and `list.unique()`",
        "drop" => "write `import \"collections\"` and `list.skip(n)`; `list.pop()` takes the last item away",
        "chunk" | "batched" | "windowed" => "write `import \"collections\"` and `list.chunks(size)`",
        "shuffle" | "choice" | "sample" => "write `import \"collections\"` and `list.shuffled()` or `list.pick_one()`, in a function with `needs { Random }`",
        "average" | "avg" | "stdev" | "std" => "write `import \"math\"` and `mean(list)` or `deviation(list)`, for a list of `float`",
        "capitalize" | "title" | "titlecase" => "write `import \"text\"` and `text.capitalized()` or `text.title_case()`",
        "findall" | "finditer" | "matchAll" | "match_all" | "fullmatch" => "write `import \"patterns\"` and `pattern(\"[0-9]+\").all_in(text)`",
        "strftime" | "toISOString" | "isoformat" | "strptime" => "write `import \"dates\"`, which has `iso()`, `format_date(\"D MMMM YYYY\")` and `read_date(text)`",
        "every" => "write `list.all(x => ...)`",
        "some" => "write `list.any(x => ...)`",
        "first" => "write `list[0]`, after checking `list.len()`",
        "last" => "write `list[list.len() - 1]`, after checking `list.len()`",
        "insert" | "set" | "put" => "write `map[key] = value`; in a list, `list[i] = value` or `list.push(x)`",
        "contains_key" | "containsKey" | "has_key" => "write `map.has(key)`",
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

    /// Gives a file its text that was added without one.
    pub fn fill(&mut self, id: u32, text: &str) {
        self.files[id as usize].text = text.replace("\r\n", "\n");
    }

    pub fn text(&self, id: u32) -> &str {
        &self.files[id as usize].text
    }

    /// The file that a span is in.
    pub fn name(&self, span: Span) -> &str {
        &self.files[span.src as usize].name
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
