//! Text to tokens.

use crate::diag::{habit, Diag, Res, Span};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Int(i64),
    Float(f64),
    Str(Vec<StrPart>),
    Ident(String),
    /// Keywords and punctuation.
    Sym(&'static str),
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StrPart {
    Lit(String),
    /// The tokens inside `${ }`, ending with `Eof`.
    Expr(Vec<Token>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    /// True when a line break comes before this token.
    pub nl: bool,
    /// Nothing is before it on its line, not even spaces.
    pub edge: bool,
    /// A comment is between the token before it on the same line and this one.
    pub noted: bool,
}

pub const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "struct", "enum", "service", "layer", "needs", "provide", "test", "if", "else",
    "match", "while", "for", "in", "return", "break", "continue", "assert", "true", "false", "none",
    "import", "private",
];

// Longer symbols come first.
const SYMBOLS: &[&str] = &[
    "..=", "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "..", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "+", "-",
    "*", "/", "%", "=", "<", ">", "!", "&", "|", "^", "~", "?", ".", ",", ":", ";", "(", ")", "[", "]", "{", "}",
];

const MAX_NESTING: u32 = 32;

pub fn lex(text: &str, src: u32) -> Res<Vec<Token>> {
    Lexer { text, src, pos: 0 }.run(0)
}

struct Lexer<'a> {
    text: &'a str,
    src: u32,
    pos: usize,
}

impl Lexer<'_> {
    fn span(&self, start: usize) -> Span {
        Span { src: self.src, start: start as u32, end: self.pos as u32 }
    }

    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn eat_while(&mut self, f: impl Fn(char) -> bool) {
        while let Some(c) = self.peek().filter(|c| f(*c)) {
            self.pos += c.len_utf8();
        }
    }

    /// With `nesting > 0` this reads the inside of `${ }` and stops after its `}`.
    fn run(&mut self, nesting: u32) -> Res<Vec<Token>> {
        let mut out = Vec::new();
        let (mut nl, mut noted) = (false, false);
        let mut braces = 0u32;
        loop {
            let start = self.pos;
            let Some(c) = self.peek() else {
                let span = self.span(start);
                if nesting > 0 {
                    let mut d = Diag::new(span, "this `${` is never closed");
                    d.at_eof = true;
                    return Err(d);
                }
                out.push(Token { tok: Tok::Eof, span, nl: true, edge: true, noted });
                return Ok(out);
            };
            let rest = &self.text[self.pos..];
            if c.is_whitespace() {
                nl |= c == '\n';
                self.pos += c.len_utf8();
                continue;
            }
            if rest.starts_with("//") {
                noted |= !nl && !out.is_empty();
                self.eat_while(|c| c != '\n');
                continue;
            }
            let tok = if c.is_ascii_digit() {
                self.number()?
            } else if c.is_alphabetic() || c == '_' {
                self.eat_while(|c| c.is_alphanumeric() || c == '_');
                let word = &self.text[start..self.pos];
                match KEYWORDS.iter().find(|k| **k == word) {
                    Some(k) => Tok::Sym(k),
                    None => Tok::Ident(word.to_string()),
                }
            } else if c == '"' {
                self.string(nesting)?
            } else if let Some(s) = SYMBOLS.iter().find(|s| rest.starts_with(**s)) {
                self.pos += s.len();
                if *s == "{" {
                    braces += 1;
                } else if *s == "}" {
                    if braces == 0 && nesting > 0 {
                        out.push(Token { tok: Tok::Eof, span: self.span(start), nl: false, edge: false, noted: false });
                        return Ok(out);
                    }
                    braces = braces.saturating_sub(1);
                }
                Tok::Sym(s)
            } else {
                self.pos += c.len_utf8();
                let mut d = Diag::new(self.span(start), format!("unexpected character `{c}`"));
                d.help = habit(&c.to_string()).map(String::from);
                return Err(d);
            };
            let edge = self.text[..start].ends_with('\n') || start == 0;
            out.push(Token { tok, span: self.span(start), nl, edge, noted });
            (nl, noted) = (false, false);
        }
    }

    fn number(&mut self) -> Res<Tok> {
        let start = self.pos;
        for (prefix, base) in [("0x", 16), ("0b", 2)] {
            if self.text[start..].starts_with(prefix) {
                self.pos += 2;
                self.eat_while(|c| c.is_alphanumeric() || c == '_');
                let digits = self.text[start + 2..self.pos].replace('_', "");
                // All 64 bits can be written, so the highest one makes the number negative.
                return u64::from_str_radix(&digits, base).map(|n| Tok::Int(n as i64)).map_err(|_| {
                    Diag::new(self.span(start), "this isn't a number of up to 64 bits")
                        .help("write bytes like `0xff` and bits like `0b1010`")
                });
            }
        }
        let digit = |c: char| c.is_ascii_digit() || c == '_';
        self.eat_while(digit);
        let mut float = false;
        let mut next = self.text[self.pos..].chars();
        // `1.5` is a float, but `1..5` and `1.abs()` are not.
        if next.next() == Some('.') && next.next().is_some_and(|c| c.is_ascii_digit()) {
            float = true;
            self.pos += 1;
            self.eat_while(digit);
        }
        if self.peek().is_some_and(|c| c.is_alphabetic()) {
            self.eat_while(|c| c.is_alphanumeric());
            return Err(Diag::new(self.span(start), "a number can't be followed directly by letters")
                .help("numbers are written like `1000`, `1_000` or `0.5`"));
        }
        let clean = self.text[start..self.pos].replace('_', "");
        if float {
            Ok(Tok::Float(clean.parse().expect("digits and one dot")))
        } else {
            clean.parse().map(Tok::Int).map_err(|_| {
                Diag::new(self.span(start), "this number is too large for `int`")
                    .help("the largest int is 9223372036854775807")
            })
        }
    }

    fn string(&mut self, nesting: u32) -> Res<Tok> {
        let start = self.pos;
        self.pos += 1;
        let mut parts = Vec::new();
        let mut lit = String::new();
        loop {
            let at = self.pos;
            let Some(c) = self.peek() else {
                self.pos = start + 1;
                let mut d = Diag::new(self.span(start), "this string is never closed");
                d.at_eof = true;
                return Err(d);
            };
            self.pos += c.len_utf8();
            match c {
                '"' => break,
                '\\' => {
                    let e = self.peek();
                    self.pos += e.map_or(0, char::len_utf8);
                    lit.push(match e {
                        Some('n') => '\n',
                        Some('t') => '\t',
                        Some('r') => '\r',
                        Some('0') => '\0',
                        Some(c @ ('"' | '\\' | '$')) => c,
                        _ => {
                            return Err(Diag::new(self.span(at), "unknown escape")
                                .help("use one of \\n \\t \\r \\0 \\\" \\\\ \\$"))
                        }
                    });
                }
                '$' if self.peek() == Some('{') => {
                    self.pos += 1;
                    if nesting >= MAX_NESTING {
                        return Err(Diag::new(self.span(at), "strings are nested too deeply"));
                    }
                    if !lit.is_empty() {
                        parts.push(StrPart::Lit(std::mem::take(&mut lit)));
                    }
                    parts.push(StrPart::Expr(self.run(nesting + 1)?));
                }
                c => lit.push(c),
            }
        }
        if !lit.is_empty() || parts.is_empty() {
            parts.push(StrPart::Lit(lit));
        }
        Ok(Tok::Str(parts))
    }
}

#[test]
fn editors_know_all_keywords() {
    let grammar = include_str!("../editors/vscode/fire.tmLanguage.json");
    let words: Vec<&str> = grammar.split(|c: char| !c.is_ascii_lowercase()).collect();
    // A `\b` in front of a word is part of its pattern.
    let missing = KEYWORDS.iter().filter(|k| !words.contains(k) && !words.contains(&&*format!("b{k}")));
    assert_eq!(missing.collect::<Vec<_>>(), Vec::<&&str>::new());
}
