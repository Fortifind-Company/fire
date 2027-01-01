//! What the library `database` is built on: SQLite, and the way between its values and those of Fire.

use crate::bytes;
use crate::ir::{DbTypes, Program};
use crate::json::{self, Shape, JSON};
use crate::runtime::{show_text, Value};
use crate::text::Text;
use crate::values::{Key, Map};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::types::ValueRef;
use rusqlite::{ffi, Connection, Error, ErrorCode, OpenFlags, Statement};
use std::borrow::Cow;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// An open database. It is closed when nothing uses it any more.
pub struct Database {
    /// Empty when it is only in memory.
    path: String,
    conn: Connection,
    /// Transactions that are open, outermost first, and whether each is a real one. Those inside
    /// another are savepoints.
    levels: RefCell<Vec<bool>>,
}

/// Which transactions were open at some point.
pub struct Mark {
    levels: usize,
    open: bool,
}

/// How long to wait while another program writes to the same database. It must be long: on Windows,
/// SQLite 3.55 needs about 10 ms for a commit while another program uses the file too, and it
/// doesn't make them take turns.
const PATIENCE: Duration = Duration::from_secs(20);
/// Commands that are kept ready for the next time.
const READY: usize = 100;
/// How much of a file is kept in memory at most, in KiB.
const MEMORY: i64 = 16 * 1024;

const LOST_ROWS: &str = "`Db.run` would lose the rows of this SQL: use `find`";
const NO_ROWS: &str = "this SQL gives no rows: use `Db.run`, or add `returning id`";

pub fn is_in_memory(path: &str) -> bool {
    path.is_empty() || path == ":memory:"
}

impl Database {
    pub fn open(path: &str) -> Result<Database, String> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if is_in_memory(path) {
            let conn = Connection::open_in_memory_with_flags(flags).and_then(|mut conn| {
                conn.pragma_update(None, "temp_store", "memory")?;
                conn.authorizer(Some(stay_in_memory))?;
                Ok(conn)
            });
            return Ok(Self::with(String::new(), conn.map_err(|e| e.to_string())?));
        }
        let folder = Path::new(path).parent().filter(|f| !f.as_os_str().is_empty() && !f.is_dir());
        if let Some(folder) = folder {
            return Err(format!("can't open {path}: there's no folder {}", folder.display()));
        }
        // SQLite would take a path like this for an address.
        let place = if path.starts_with("file:") { format!("./{path}") } else { path.to_string() };
        let start = || {
            let conn = Connection::open_with_flags(&place, flags)?;
            conn.busy_timeout(PATIENCE)?;
            conn.pragma_update(None, "cache_size", -MEMORY)?;
            // This way of writing is many times faster, and others can read meanwhile. Databases that
            // other programs made stay as they are. One without tables is new, or another program is
            // making it right now, so the size of the file would not be enough to know.
            let tables: i64 = conn.query_row("pragma schema_version", [], |r| r.get(0))?;
            let ask = if tables == 0 { "pragma journal_mode = wal" } else { "pragma journal_mode" };
            let mode: String = conn.query_row(ask, [], |r| r.get(0))?;
            if mode == "wal" {
                conn.pragma_update(None, "synchronous", "normal")?;
            }
            Ok(conn)
        };
        let began = Instant::now();
        loop {
            let e: Error = match start() {
                Ok(conn) => return Ok(Self::with(path.to_string(), conn)),
                Err(e) => e,
            };
            return Err(match e.sqlite_error_code() {
                // SQLite doesn't wait by itself while another program is making the same file.
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) if began.elapsed() < PATIENCE => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => in_use(path),
                Some(ErrorCode::NotADatabase) => format!("{path} isn't a database"),
                Some(ErrorCode::CannotOpen) => format!("can't open {path}"),
                _ => format!("can't open {path}: {}", plain(&e)),
            });
        }
    }

    fn with(path: String, conn: Connection) -> Database {
        conn.set_prepared_statement_cache_capacity(READY);
        Database { path, conn, levels: RefCell::default() }
    }

    /// What went wrong, for the person who wrote the program.
    fn why(&self, e: &Error) -> String {
        match e.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) => format!("{} isn't a database", self.path),
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => in_use(&self.path),
            Some(ErrorCode::ReadOnly) => format!("{} can't be changed: it may only be read", self.path),
            Some(ErrorCode::AuthorizationForStatementDenied) => {
                "a database in memory can't reach files".to_string()
            }
            _ => plain(e),
        }
    }

    /// Runs commands that change something. Gives the number of changed rows and the id of the row
    /// that was added last.
    pub fn run(&self, text: &str, values: &[Value]) -> Result<(i64, i64), String> {
        let mut count = 0;
        let mut step = |one: &str, s: &mut Statement, values: &[Value]| {
            // This also counts what triggers do, so it only shows whether there was a change.
            let before = self.conn.total_changes();
            self.step(one, s, values)?;
            if self.conn.total_changes() != before {
                count += self.conn.changes() as i64;
            }
            Ok::<_, String>(())
        };
        match commands(text).as_slice() {
            [] => return Err("this SQL is empty".to_string()),
            // The ones that are used again and again have one command.
            [one] => {
                let mut s = self.conn.prepare_cached(one).map_err(|e| self.why(&e))?;
                step(one, &mut s, values)?;
            }
            all => {
                let mut left = values;
                for one in all {
                    let mut s = self.conn.prepare(one).map_err(|e| self.why(&e))?;
                    let (own, rest) = left.split_at(s.parameter_count().min(left.len()));
                    step(one, &mut s, own)?;
                    left = rest;
                }
                if !left.is_empty() {
                    return Err(places(values.len() - left.len(), values.len()));
                }
            }
        }
        Ok((count, if count == 0 { 0 } else { self.conn.last_insert_rowid() }))
    }

    fn step(&self, text: &str, s: &mut Statement, values: &[Value]) -> Result<(), String> {
        if s.column_count() > 0 && s.readonly() && is_question(text) {
            return Err(LOST_ROWS.to_string());
        }
        bind(s, values)?;
        let mut rows = s.raw_query();
        while rows.next().map_err(|e| self.why(&e))?.is_some() {}
        Ok(())
    }

    /// The names of the columns, and all values as `read` expects them. A negative limit is none.
    pub fn rows(&self, text: &str, values: &[Value], limit: i64) -> Result<(Vec<String>, Vec<u8>), String> {
        let all = commands(text);
        let [one] = all.as_slice() else {
            return Err(format!("this should be one SQL command, not {}", all.len()));
        };
        let mut s = self.conn.prepare_cached(one).map_err(|e| self.why(&e))?;
        if s.column_count() == 0 {
            return Err(NO_ROWS.to_string());
        }
        bind(&mut s, values)?;
        let names = |s: &Statement| s.column_names().map(str::to_string).collect::<Vec<_>>();
        let mut columns = None;
        let mut out = Vec::new();
        let mut left = if limit < 0 { i64::MAX } else { limit };
        let mut rows = s.raw_query();
        while let Some(row) = rows.next().map_err(|e| self.why(&e))? {
            // Asked now, because a table may have changed since the command was made ready.
            let columns = columns.get_or_insert_with(|| names(row.as_ref()));
            for i in 0..columns.len() {
                write_cell(row.get_ref(i).map_err(|e| self.why(&e))?, &mut out);
            }
            left -= 1;
            if left <= 0 {
                break;
            }
        }
        drop(rows);
        Ok((columns.unwrap_or_else(|| names(&s)), out))
    }

    fn command(&self, text: &str) -> Result<(), String> {
        self.conn.execute_batch(text).map_err(|e| self.why(&e))
    }

    pub fn begin(&self) -> Result<(), String> {
        let is_real = self.conn.is_autocommit();
        // Without `immediate`, two programs that first read and then write would stop each other.
        self.command(if is_real { "begin immediate" } else { "savepoint fire" })?;
        self.levels.borrow_mut().push(is_real);
        Ok(())
    }

    /// Ends the innermost transaction and keeps or undoes its changes.
    pub fn end(&self, keep: bool) -> Result<(), String> {
        let Some(is_real) = self.levels.borrow_mut().pop() else {
            return Err("no transaction is open".to_string());
        };
        if self.conn.is_autocommit() {
            // Some mistakes, such as a full disk, end it on their own.
            return if keep { Err("the database has undone the changes of this transaction".to_string()) } else { Ok(()) };
        }
        match (is_real, keep) {
            (true, true) => self.command("commit").inspect_err(|_| drop(self.command("rollback"))),
            (true, false) => self.command("rollback"),
            (false, true) => self.command("release fire"),
            (false, false) => self.command("rollback to fire; release fire"),
        }
    }

    pub fn mark(&self) -> Mark {
        Mark { levels: self.levels.borrow().len(), open: !self.conn.is_autocommit() }
    }

    /// Undoes the transactions that were begun after `mark`, because what did it has failed.
    pub fn undo_to(&self, mark: &Mark) {
        while self.levels.borrow().len() > mark.levels {
            let _ = self.end(false);
        }
        if !mark.open && !self.conn.is_autocommit() {
            let _ = self.command("rollback");
        }
    }
}

/// Programs may use databases in memory where they may not use files, so SQL must not reach any.
fn stay_in_memory(c: AuthContext) -> Authorization {
    match c.action {
        // `vacuum` does this with an empty name.
        AuthAction::Attach { filename: "" } => Authorization::Allow,
        AuthAction::Attach { .. } | AuthAction::Unknown { .. } => Authorization::Deny,
        AuthAction::Pragma { pragma_name, .. } if pragma_name.to_ascii_lowercase().contains("store") => Authorization::Deny,
        _ => Authorization::Allow,
    }
}

fn in_use(path: &str) -> String {
    format!("another program is using {path} for too long")
}

fn plain(e: &Error) -> String {
    match e {
        Error::SqlInputError { msg, .. } if msg.starts_with("near \"?\"") => {
            format!("{msg}. A `${{...}}` is a value; for the name of a table or column write `${{sql_name(name)}}`")
        }
        Error::SqlInputError { msg, .. } | Error::SqliteFailure(_, Some(msg)) => msg.clone(),
        e => e.to_string(),
    }
}

fn places(places: usize, values: usize) -> String {
    let s = |n: usize| if n == 1 { "" } else { "s" };
    format!("this SQL has {places} place{} for {values} value{}", s(places), s(values))
}

fn bind(s: &mut Statement, values: &[Value]) -> Result<(), String> {
    if s.parameter_count() != values.len() {
        return Err(places(s.parameter_count(), values.len()));
    }
    for (i, v) in values.iter().enumerate() {
        // `SqlValue` in the library: Null, Int, Float, Text, Blob.
        let Value::Variant(_, _, parts) = v else { unreachable!("expected a `SqlValue`, got {v:?}") };
        let v = match parts.first() {
            None => ValueRef::Null,
            Some(Value::Int(i)) => ValueRef::Integer(*i),
            Some(Value::Float(f)) => ValueRef::Real(*f),
            Some(Value::Str(s)) => ValueRef::Text(s.as_bytes()),
            Some(Value::Bytes(b)) => ValueRef::Blob(b),
            Some(v) => unreachable!("a `SqlValue` never holds {v:?}"),
        };
        s.raw_bind_parameter(i + 1, v).map_err(|e| plain(&e))?;
    }
    Ok(())
}

// ---- the text of SQL ----

/// What a position in SQL is inside of.
#[derive(Clone, Copy, PartialEq)]
pub enum Inside {
    Nothing,
    /// A text or a name in quotes, which end with this character.
    Quotes(char),
    Note,
}

/// Goes over SQL and calls `f` for each character with what it is inside of. Gives that of the end.
fn scan(text: &str, mut f: impl FnMut(usize, char, Inside)) -> Inside {
    let mut inside = Inside::Nothing;
    let mut long_note = false;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        f(i, c, inside);
        let next = chars.peek().map(|n| n.1);
        inside = match (inside, c) {
            // A doubled quote ends one and begins the next, which comes to the same.
            (Inside::Quotes(end), c) if c == end => Inside::Nothing,
            (Inside::Nothing, '\'' | '"' | '`') => Inside::Quotes(c),
            (Inside::Nothing, '[') => Inside::Quotes(']'),
            (Inside::Nothing, '-') if next == Some('-') => {
                long_note = false;
                Inside::Note
            }
            (Inside::Nothing, '/') if next == Some('*') => {
                long_note = true;
                chars.next();
                Inside::Note
            }
            (Inside::Note, '\n') if !long_note => Inside::Nothing,
            (Inside::Note, '*') if long_note && next == Some('/') => {
                chars.next();
                Inside::Nothing
            }
            (now, _) => now,
        };
    }
    inside
}

/// Whether something that is put after this text would be inside quotes or a note.
pub fn ends_inside(text: &str) -> Inside {
    scan(text, |_, _, _| {})
}

/// Whether there is a `?` for a value.
pub fn has_place(text: &str) -> bool {
    let mut found = false;
    scan(text, |_, c, inside| found |= c == '?' && inside == Inside::Nothing);
    found
}

/// The commands in a text, without empty ones.
fn commands(text: &str) -> Vec<&str> {
    // A `;` at the end is the usual case, and doesn't make two.
    let short = text.trim();
    let short = short.strip_suffix(';').unwrap_or(short);
    if !short.contains(';') {
        return if first_word(short).is_empty() { vec![] } else { vec![short] };
    }
    let mut ends = Vec::new();
    scan(text, |i, c, inside| {
        if c == ';' && inside == Inside::Nothing {
            ends.push(i + 1);
        }
    });
    let mut out = Vec::new();
    let mut start = 0;
    for end in ends {
        // A trigger has commands in it. SQLite knows where it ends.
        let one = std::ffi::CString::new(&text[start..end]);
        if one.is_ok_and(|one| unsafe { ffi::sqlite3_complete(one.as_ptr()) } != 0) {
            out.push(text[start..end].trim());
            start = end;
        }
    }
    out.push(text[start..].trim());
    out.retain(|c| !first_word(c).is_empty());
    out
}

/// The first word after spaces and notes. Empty if there is nothing but those.
fn first_word(text: &str) -> &str {
    let mut left = text;
    loop {
        left = left.trim_start_matches(|c: char| c.is_whitespace() || c == ';');
        let end = match left.get(..2) {
            Some("--") => left.find('\n'),
            Some("/*") => left[2..].find("*/").map(|i| i + 3),
            _ => {
                let end = left.find(|c: char| !c.is_alphanumeric()).unwrap_or(left.len());
                return &left[..end.max(left.chars().next().map_or(0, char::len_utf8))];
            }
        };
        left = end.map_or("", |i| &left[i + 1..]);
    }
}

fn starts_with(text: &str, words: &[&str]) -> bool {
    let first = first_word(text);
    words.iter().any(|w| first.eq_ignore_ascii_case(w))
}

/// Whether this only asks for rows.
fn is_question(text: &str) -> bool {
    starts_with(text, &["select", "with", "values"])
}

/// What stands for a value in SQL after the text `before`. All values of a list go into one place,
/// so that the same command works for lists of any length.
pub fn place(before: &str, is_list: bool) -> &'static str {
    let before = before.trim_end();
    let is_in = |t: &str| {
        let t = t.trim_end();
        t.len() >= 3 && t.is_char_boundary(t.len() - 3) && {
            let end = &t[t.len() - 3..];
            end[1..].eq_ignore_ascii_case("in") && end.starts_with(|c: char| c.is_whitespace() || c == ')' || c == '"')
        }
    };
    match before.strip_suffix('(') {
        Some(t) if is_list && is_in(t) => "select value from json_each(?)",
        None if is_list && is_in(before) => "(select value from json_each(?))",
        _ => "?",
    }
}

/// Writes a name of a table or column, which can be anything.
fn write_name(name: &str, out: &mut String) {
    out.push('"');
    for (i, part) in name.split('"').enumerate() {
        if i > 0 {
            out.push_str("\"\"");
        }
        out.push_str(part);
    }
    out.push('"');
}

// ---- from Fire to SQL ----

fn sql_value(types: DbTypes, kind: u16, v: Option<Value>) -> Value {
    Value::Variant(kind, types.value, v.into_iter().collect())
}

/// A value as a `SqlValue`. What a database has no type for is written as JSON.
fn to_sql(p: &Program, types: DbTypes, v: &Value) -> Result<Value, String> {
    let text = |s: Text| sql_value(types, 3, Some(Value::Str(s)));
    Ok(match v {
        Value::Unit | Value::None => sql_value(types, 0, None),
        Value::Some(v) => to_sql(p, types, v)?,
        Value::Int(_) => sql_value(types, 1, Some(v.clone())),
        Value::Bool(b) => sql_value(types, 1, Some(Value::Int(*b as i64))),
        Value::Float(f) if f.is_nan() => return Err("a database can't hold a float that isn't a number".to_string()),
        Value::Float(_) => sql_value(types, 2, Some(v.clone())),
        Value::Str(s) => text(s.clone()),
        Value::Bytes(_) => sql_value(types, 4, Some(v.clone())),
        Value::Floats(f) => {
            let data = f.iter().flat_map(|f| f.to_le_bytes()).collect();
            sql_value(types, 4, Some(Value::Bytes(Rc::new(data))))
        }
        // `Json` holds a value itself.
        Value::Variant(_, id, parts) if *id as usize == JSON => match parts.first() {
            None => sql_value(types, 0, None),
            Some(v @ (Value::List(_) | Value::Map(_))) => text(to_json(p, v)?),
            Some(v) => to_sql(p, types, v)?,
        },
        // A plain name can be compared in SQL: `where status = 'Open'`.
        Value::Variant(i, id, parts) if parts.is_empty() => {
            text(Text::from(p.enums[*id as usize].1[*i as usize].as_str()))
        }
        v => text(to_json(p, v)?),
    })
}

fn to_json(p: &Program, v: &Value) -> Result<Text, String> {
    let mut s = String::new();
    json::write(p, v, &mut s)?;
    Ok(Text::from(s))
}

fn sql(types: DbTypes, text: String, values: Vec<Value>) -> Value {
    Value::Struct(types.sql, [Value::Str(Text::from(text)), Value::List(Rc::new(values))].into_iter().collect())
}

/// A `Sql` from the parts of a text: SQL, a value, SQL, a value, and so on.
pub fn put_together(p: &Program, types: DbTypes, parts: &[Value]) -> Result<Value, String> {
    let mut text = String::new();
    let mut values = Vec::with_capacity(parts.len() / 2);
    for (i, v) in parts.iter().enumerate() {
        let v = if let Value::Some(v) = v { v } else { v };
        match v {
            Value::Str(s) if i % 2 == 0 => text.push_str(s),
            Value::Struct(id, fields) if *id == types.sql => {
                let (Value::Str(t), Value::List(vs)) = (&fields[0], &fields[1]) else { unreachable!("the fields of `Sql`") };
                text.push_str(t);
                values.extend(vs.iter().cloned());
            }
            v => {
                let is_list = matches!(v, Value::List(_) | Value::Ints(_) | Value::Reals(_) | Value::Bools(_) | Value::Rows(_) | Value::Floats(_));
                let place = place(&text, is_list);
                // These are the only lists that JSON would change.
                if place != "?" && matches!(v, Value::List(all) if matches!(all.first(), Some(Value::Bytes(_)))) {
                    return Err("`in` can't look for `bytes`".to_string());
                }
                text.push_str(place);
                values.push(match place {
                    "?" => to_sql(p, types, v)?,
                    _ => sql_value(types, 3, Some(Value::Str(to_json(p, v)?))),
                });
            }
        }
    }
    Ok(sql(types, text, values))
}

/// The names and values of a row that comes from a struct or a map.
fn fields<'a>(p: &'a Program, row: &'a Value) -> Result<Vec<(Cow<'a, str>, Cow<'a, Value>)>, String> {
    match row {
        Value::Struct(id, values) => {
            let names = p.structs[*id as usize].1.iter().map(|n| Cow::Borrowed(json::json_name(n)));
            Ok(names.zip(values.iter().map(Cow::Borrowed)).collect())
        }
        Value::Map(m) => Ok(m.iter().map(|(k, v)| (Cow::Owned(show_text(p, &k.0)), Cow::Owned(v))).collect()),
        _ => Err("a row is a struct, with a field for each column".to_string()),
    }
}

/// `insert into ...` for a row. A field that is `none` is left out, so the database can fill it in.
pub fn insert(p: &Program, types: DbTypes, table: &str, row: &Value) -> Result<Value, String> {
    let mut text = String::with_capacity(200);
    text.push_str("insert into ");
    write_name(table, &mut text);
    let mut values = Vec::new();
    for (name, v) in fields(p, row)?.into_iter().filter(|(_, v)| !matches!(**v, Value::None)) {
        text.push_str(if values.is_empty() { " (" } else { ", " });
        write_name(&name, &mut text);
        values.push(to_sql(p, types, &v)?);
    }
    if values.is_empty() {
        text.push_str(" default values");
    } else {
        text.push_str(") values (?");
        (1..values.len()).for_each(|_| text.push_str(", ?"));
        text.push(')');
    }
    Ok(sql(types, text, values))
}

/// `update ... where id = ...` for a row.
pub fn update(p: &Program, types: DbTypes, table: &str, row: &Value) -> Result<Value, String> {
    let mut all = fields(p, row)?;
    let Some(id) = all.iter().position(|(n, _)| n == "id") else {
        return Err("`update` finds the row by its field `id`, and this has none".to_string());
    };
    let (_, id) = all.remove(id);
    if all.is_empty() {
        return Err("there is nothing to update besides the `id`".to_string());
    }
    let mut text = "update ".to_string();
    write_name(table, &mut text);
    for (i, (name, _)) in all.iter().enumerate() {
        text.push_str(if i == 0 { " set " } else { ", " });
        write_name(name, &mut text);
        text.push_str(" = ?");
    }
    text.push_str(" where \"id\" = ?");
    let values = all.iter().map(|(_, v)| v).chain([&id]).map(|v| to_sql(p, types, v)).collect::<Result<_, _>>()?;
    Ok(sql(types, text, values))
}

// ---- from SQL to Fire ----

/// Rows travel as bytes: for each value its kind, and then a number, or a length and the text.
fn write_cell(v: ValueRef, out: &mut Vec<u8>) {
    let mut long = |kind: u8, b: &[u8]| {
        out.push(kind);
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        out.extend_from_slice(b);
    };
    match v {
        ValueRef::Null => out.push(0),
        ValueRef::Integer(i) => {
            out.push(1);
            out.extend_from_slice(&i.to_le_bytes());
        }
        ValueRef::Real(f) => {
            out.push(2);
            out.extend_from_slice(&f.to_le_bytes());
        }
        // Other programs can put anything into a text.
        ValueRef::Text(t) => match std::str::from_utf8(t) {
            Ok(_) => long(3, t),
            Err(_) => long(3, String::from_utf8_lossy(t).as_bytes()),
        },
        ValueRef::Blob(b) => long(4, b),
    }
}

#[derive(Clone, Copy)]
enum Cell<'a> {
    Null,
    Int(i64),
    Float(f64),
    Text(&'a str),
    Blob(&'a [u8]),
}

impl Cell<'_> {
    fn kind(self) -> &'static str {
        match self {
            Cell::Null => "NULL",
            Cell::Int(_) => "a whole number",
            Cell::Float(_) => "a number with a fraction",
            Cell::Text(_) => "a text",
            Cell::Blob(_) => "bytes",
        }
    }
}

/// The next value in `data`, or nothing when it is damaged.
fn read_cell<'a>(data: &mut &'a [u8]) -> Option<Cell<'a>> {
    let (kind, rest) = data.split_first()?;
    let (cell, rest) = match kind {
        0 => (Cell::Null, rest),
        1 | 2 => {
            let (b, rest) = rest.split_first_chunk::<8>()?;
            (if *kind == 1 { Cell::Int(i64::from_le_bytes(*b)) } else { Cell::Float(f64::from_le_bytes(*b)) }, rest)
        }
        3 | 4 => {
            let (len, rest) = rest.split_first_chunk::<4>()?;
            let (b, rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
            (if *kind == 3 { Cell::Text(std::str::from_utf8(b).ok()?) } else { Cell::Blob(b) }, rest)
        }
        _ => return None,
    };
    *data = rest;
    Some(cell)
}

/// How the columns of an answer fit a type.
enum Plan<'a> {
    /// For each field its column, its shape and its name.
    Struct(usize, Vec<(Option<usize>, usize, &'a str)>),
    Map(usize),
    Json,
    One,
}

struct Reader<'a> {
    p: &'a Program,
    shapes: &'a [Shape],
    columns: &'a [&'a str],
}

/// The columns for people: `id`, `name`.
fn listed(columns: &[&str]) -> String {
    columns.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ")
}

/// Which column each field gets. Fails if one that must be there is missing.
pub fn fit<'a>(
    names: impl Iterator<Item = (&'a str, bool)>,
    columns: &[&str],
    type_name: &str,
) -> Result<Vec<Option<usize>>, String> {
    names
        .map(|(name, is_optional)| {
            let name = json::json_name(name);
            let mut found = (0..columns.len()).filter(|i| columns[*i] == name);
            match (found.next(), found.next()) {
                (Some(_), Some(_)) => {
                    Err(format!("this SQL gives two columns with the name `{name}`: rename one, like `users.id as user_id`"))
                }
                (None, _) if !is_optional => {
                    Err(format!("`{type_name}` needs a column `{name}`, but this SQL gives {}", listed(columns)))
                }
                (i, _) => Ok(i),
            }
        })
        .collect()
}

pub fn only_one(columns: usize) -> String {
    format!("this SQL gives {columns} columns, so each row needs a struct with a field for each of them")
}

/// Makes a list of values with the first shape in `shapes` from rows.
pub fn read(p: &Program, shapes: &[Shape], rows: &[Value]) -> Result<Value, String> {
    let (columns, Value::Bytes(data)) = (&rows[0], &rows[1]) else { unreachable!("the fields of `Rows`") };
    let columns: Vec<Value> = columns.items().collect();
    let columns: Vec<&str> = columns.iter().map(|c| if let Value::Str(s) = c { s.as_str() } else { "" }).collect();
    // Rows can be optional, but only one value can be NULL as a whole.
    let (root, is_optional) = match &shapes[0] {
        Shape::Opt(s) if matches!(shapes[*s], Shape::Struct(..) | Shape::Map(..) | Shape::Json) => (*s, true),
        _ => (0, false),
    };
    let plan = match &shapes[root] {
        Shape::Struct(id, fields) => {
            let (type_name, names) = &p.structs[*id];
            let own = names.iter().map(|n| n.as_str());
            let optional = fields.iter().map(|f| matches!(shapes[*f], Shape::Opt(_)));
            let found = fit(own.clone().zip(optional), &columns, type_name)?;
            Plan::Struct(*id, found.into_iter().zip(fields).zip(own).map(|((c, s), n)| (c, *s, n)).collect())
        }
        Shape::Map(k, v) if !matches!(shapes[*k], Shape::Int) => Plan::Map(*v),
        Shape::Json => Plan::Json,
        _ if columns.len() == 1 => Plan::One,
        _ => return Err(only_one(columns.len())),
    };
    let r = Reader { p, shapes, columns: &columns };
    let mut data = data.as_slice();
    let mut cells = Vec::with_capacity(columns.len());
    let mut out = Vec::new();
    if columns.is_empty() && !data.is_empty() {
        return Err("these rows are damaged".to_string());
    }
    while !data.is_empty() {
        cells.clear();
        for _ in 0..columns.len() {
            cells.push(read_cell(&mut data).ok_or("these rows are damaged")?);
        }
        let place = |i: usize| (out.len() + 1, i);
        let row = match &plan {
            Plan::Struct(id, fields) => {
                let one = |(column, shape, _): &(Option<usize>, usize, &str)| match column {
                    Some(i) => r.value(*shape, cells[*i], place(*i)),
                    None => Ok(Value::None),
                };
                Value::Struct(*id as u32, fields.iter().map(one).collect::<Result<Vec<_>, _>>()?.into())
            }
            Plan::Map(shape) => r.map(|i| r.value(*shape, cells[i], place(i)))?,
            Plan::Json => Value::Variant(5, JSON as u32, std::iter::once(r.map(|i| Ok(raw(cells[i])))?).collect()),
            Plan::One => r.value(root, cells[0], place(0))?,
        };
        out.push(if is_optional { Value::Some(Rc::new(row)) } else { row });
    }
    Ok(Value::list(out))
}

/// A value of the prelude's `Json`.
fn raw(c: Cell) -> Value {
    let (i, v) = match c {
        Cell::Null => return Value::Variant(0, JSON as u32, std::iter::empty().collect()),
        Cell::Int(i) => (2, Value::Float(i as f64)),
        Cell::Float(f) => (2, Value::Float(f)),
        Cell::Text(t) => (3, Value::Str(Text::from(t))),
        Cell::Blob(b) => (3, Value::Str(Text::from(bytes::to_base64(b)))),
    };
    Value::Variant(i, JSON as u32, std::iter::once(v).collect())
}

impl Reader<'_> {
    fn map(&self, one: impl Fn(usize) -> Result<Value, String>) -> Result<Value, String> {
        let items = self.columns.iter().enumerate().map(|(i, c)| Ok((Key(Value::Str(Text::from(*c))), one(i)?)));
        Ok(Value::Map(Rc::new(items.collect::<Result<Map, String>>()?)))
    }

    /// `at` is the row, counted from 1, and the column.
    fn value(&self, shape: usize, cell: Cell, at: (usize, usize)) -> Result<Value, String> {
        let place = || format!("in the column `{}` of row {}", self.columns[at.1], at.0);
        let wrong = |wanted: &str| {
            let help = if matches!(cell, Cell::Null) { "; make the type optional, with `?`" } else { "" };
            Err(format!("expected {wanted}, found {} {}{help}", cell.kind(), place()))
        };
        Ok(match (&self.shapes[shape], cell) {
            (Shape::Opt(_), Cell::Null) => Value::None,
            (Shape::Opt(t), cell) => Value::Some(Rc::new(self.value(*t, cell, at)?)),
            (Shape::Json, cell) => raw(cell),
            (Shape::Unit, Cell::Null) => Value::Unit,
            (Shape::Int, Cell::Int(i)) => Value::Int(i),
            (Shape::Int, Cell::Float(f)) if f.fract() == 0.0 && f.abs() < 9e15 => Value::Int(f as i64),
            (Shape::Int, _) => return wrong("a whole number"),
            (Shape::Float, Cell::Int(i)) => Value::Float(i as f64),
            (Shape::Float, Cell::Float(f)) => Value::Float(f),
            (Shape::Float, _) => return wrong("a number"),
            (Shape::Bool, Cell::Int(i @ (0 | 1))) => Value::Bool(i == 1),
            (Shape::Bool, _) => return wrong("a bool, which is 0 or 1"),
            (Shape::Str, Cell::Text(t)) => Value::Str(Text::from(t)),
            (Shape::Str, _) => return wrong("a text"),
            (Shape::Bytes, Cell::Blob(b)) => Value::Bytes(Rc::new(b.to_vec())),
            (Shape::Bytes, _) => return wrong("bytes"),
            (Shape::Floats, Cell::Blob(b)) if b.len() % 8 == 0 => {
                let (all, _) = b.as_chunks::<8>();
                Value::Floats(Rc::new(all.iter().map(|b| f64::from_le_bytes(*b)).collect()))
            }
            (Shape::Enum(id, variants), Cell::Text(t)) if !t.starts_with('{') => {
                let (name, names) = &self.p.enums[*id];
                match names.iter().zip(variants).position(|(n, values)| n == t && values.is_empty()) {
                    Some(i) => Value::Variant(i as u16, *id as u32, std::iter::empty().collect()),
                    None => return Err(format!("`{name}` has no variant {t:?}, which is {}", place())),
                }
            }
            // The rest is kept as JSON.
            (_, Cell::Text(t)) => {
                json::read_part(self.p, self.shapes, shape, t).map_err(|e| format!("{e} {}", place()))?
            }
            _ => return wrong("a text with JSON"),
        })
    }
}

// ---- checking before a program runs ----

/// SQL that is written in a program as a whole.
pub struct Query {
    pub text: String,
    /// The name of the type for its rows and its fields, with those that may be missing. No fields
    /// mean that it holds one value.
    pub row: Option<(String, Vec<(String, bool)>)>,
    /// Whether it is for `Db.run`.
    pub is_run: bool,
}

/// Whether a command makes or changes tables.
pub fn changes_tables(text: &str) -> bool {
    commands(text).iter().any(|c| starts_with(c, &["create", "alter"]))
}

/// Knows the tables that a program makes, and finds mistakes in its SQL with them.
pub struct Checker {
    /// None if SQLite doesn't start, which would only leave out the check.
    conn: Option<Connection>,
    /// Tables that aren't the same everywhere in the program.
    unsure: Vec<String>,
    /// Whether the program could change tables in ways that can't be seen here.
    pub is_unsure: bool,
}

impl Checker {
    pub fn new<'a>(queries: impl Iterator<Item = &'a Query>) -> Checker {
        let mut c = Checker { conn: Connection::open_in_memory().ok(), unsure: vec![], is_unsure: false };
        for q in queries {
            for one in commands(&q.text) {
                if starts_with(one, &["create"]) {
                    c.create(one);
                } else if starts_with(one, &["alter"]) {
                    c.alter(one);
                }
            }
        }
        c
    }

    /// How each table was made.
    fn tables(&self) -> Vec<(String, String)> {
        let ask = |conn: &Connection| {
            let all = "select type, name, sql from sqlite_master union all select type, name, sql from sqlite_temp_master";
            let mut s = conn.prepare(&format!("select lower(name), sql from ({all}) where type in ('table', 'view') and sql is not null"))?;
            let all = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            all.collect::<Result<Vec<_>, Error>>()
        };
        self.conn.as_ref().and_then(|c| ask(c).ok()).unwrap_or_default()
    }

    fn create(&mut self, command: &str) {
        let Some(conn) = &self.conn else { return };
        // A second database of its own shows what this command makes.
        let made = Connection::open_in_memory().and_then(|own| {
            own.execute_batch(command)?;
            Ok(Checker { conn: Some(own), unsure: vec![], is_unsure: false }.tables())
        });
        let known = self.tables();
        let plain = |sql: &str| sql.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        if let Ok(made) = made {
            for (name, sql) in &made {
                if known.iter().any(|(n, s)| n == name && plain(s) != plain(sql)) {
                    self.unsure.push(name.clone());
                }
            }
        }
        let _ = conn.execute_batch(command);
    }

    fn alter(&mut self, command: &str) {
        let Some(conn) = &self.conn else { return };
        let words = command.to_lowercase();
        if words.contains("rename") || words.contains("drop") || conn.execute_batch(command).is_err() {
            // Some of the program may run before this and some after it.
            let names = self.tables().into_iter().map(|t| t.0).filter(|n| words.contains(n.as_str()));
            self.unsure.extend(names.collect::<Vec<_>>());
        }
    }

    /// What is wrong with some SQL, if that is certain.
    pub fn mistake(&self, q: &Query) -> Option<String> {
        let conn = self.conn.as_ref()?;
        let all = commands(&q.text);
        if all.is_empty() {
            return Some("this SQL is empty".to_string());
        }
        let words = q.text.to_lowercase();
        let is_sure = !self.is_unsure && !self.unsure.iter().any(|t| words.contains(t.as_str()));
        for one in &all {
            let s = match conn.prepare(one) {
                Ok(s) => s,
                Err(e) => {
                    let why = plain(&e);
                    let in_form = why.contains("syntax error")
                        || why.starts_with("unrecognized token")
                        || why.starts_with("incomplete input")
                        || why.starts_with("no such function")
                        || why.starts_with("all VALUES must");
                    let in_tables = why.starts_with("no such column")
                        || why.starts_with("ambiguous column name")
                        || why.starts_with("wrong number of arguments")
                        || why.contains("has no column named")
                        || (why.contains("values for") && why.contains("column"))
                        || (why.contains("values were supplied") && why.contains("column"));
                    if in_form || in_tables && is_sure {
                        return Some(why);
                    }
                    continue;
                }
            };
            let columns: Vec<&str> = s.column_names().collect();
            if q.is_run {
                if !columns.is_empty() && s.readonly() && is_question(one) {
                    return Some(LOST_ROWS.to_string());
                }
                continue;
            }
            if columns.is_empty() {
                return Some(NO_ROWS.to_string());
            }
            match &q.row {
                _ if !is_sure => {}
                Some((_, fields)) if fields.is_empty() && columns.len() != 1 => return Some(only_one(columns.len())),
                Some((name, fields)) => {
                    if let Err(why) = fit(fields.iter().map(|(n, o)| (n.as_str(), *o)), &columns, name) {
                        return Some(why);
                    }
                }
                None => {}
            }
        }
        if !q.is_run && all.len() > 1 {
            return Some(format!("this should be one SQL command, not {}", all.len()));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_commands() {
        assert_eq!(commands("select 1"), ["select 1"]);
        assert_eq!(commands(" select ';' ; "), ["select ';' ;"]);
        assert_eq!(commands("a; b;\n-- c; d\n"), ["a;", "b;"]);
        assert_eq!(commands("-- only a note"), [] as [&str; 0]);
        assert_eq!(commands("  ;  "), [] as [&str; 0]);
        let trigger = "create trigger t after insert on a begin delete from b; delete from c; end;";
        assert_eq!(commands(&format!("{trigger} select 1;")), [trigger, "select 1;"]);
        assert_eq!(commands("select 'it''s; fine'; select 2"), ["select 'it''s; fine';", "select 2"]);
    }

    #[test]
    fn finds_first_words() {
        assert_eq!(first_word("  -- a note\n /* and\n one */ SELECT * from x"), "SELECT");
        assert_eq!(first_word("(select 1)"), "(");
        assert_eq!(first_word("é1 x"), "é1");
        assert_eq!(first_word("-- a note"), "");
        assert_eq!(first_word("/*/ one note */ drop"), "drop");
        assert_eq!(first_word("  "), "");
        assert_eq!(first_word("/* x */"), "");
        assert_eq!(first_word("values(1)"), "values");
    }

    #[test]
    fn knows_quotes() {
        assert!(ends_inside("select 'a") == Inside::Quotes('\''));
        assert!(ends_inside("select 'a''") == Inside::Quotes('\''));
        assert!(ends_inside("select 'a'") == Inside::Nothing);
        assert!(ends_inside("select \"a") == Inside::Quotes('"'));
        assert!(ends_inside("-- it's\nselect ") == Inside::Nothing);
        assert!(ends_inside("-- it's") == Inside::Note);
        assert!(ends_inside("/* it's */ ") == Inside::Nothing);
        assert!(!has_place("select '?' -- ?"));
        assert!(has_place("select ? "));
    }

    #[test]
    fn knows_lists() {
        assert_eq!(place("where id in (", true), "select value from json_each(?)");
        assert_eq!(place("where id NOT IN ( ", true), "select value from json_each(?)");
        assert_eq!(place("where id in ", true), "(select value from json_each(?))");
        assert_eq!(place("where id in (", false), "?");
        assert_eq!(place("where begin (", true), "?");
        assert_eq!(place("values (", true), "?");
        assert_eq!(place("in", true), "?");
        assert_eq!(place("é (", true), "?");
    }
}
