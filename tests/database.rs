//! The library `database`. Its answers for random rows were also compared with those of Python's
//! `sqlite3` on the same files.

mod common;

use common::*;
use std::path::PathBuf;

const START: &str = "import \"database\"
enum Kind { Open, Paid, Late(int) }
struct Row { id: int, name: str, age: int?, kind: Kind, tags: [str], good: bool, size: float, data: bytes }
struct NewRow { name: str, age: int?, kind: Kind, tags: [str], good: bool, size: float, data: bytes }
fn row(name: str) -> NewRow { NewRow { name: name, age: none, kind: .Open, tags: [], good: true, size: 1.5, data: \"é\".to_bytes() } }
fn make() -> Result<Changes, str> needs { Db } {
    Db.run(\"create table rows (id integer primary key, name text not null unique, age integer, kind text not null, tags text not null, good integer not null, size real not null, data blob not null)\")
}\n";

/// `body` works with an empty database in memory that has a table, and prints these lines.
fn with(body: &str, want: &str) {
    program(&format!("{START}fn work() -> Result<(), str> needs {{ Db }} {{\nmake()?\n{body}\n.Ok(())\n}}\nfn main() {{ provide {{ MemDb }} {{ match work() {{ .Ok(_) => {{}}, .Err(why) => print(\"error: ${{why}}\") }} }} }}"), want);
}

/// `fire check` finds this mistake in `body`.
fn wrong(body: &str, want: &str) {
    rejects(&format!("{START}fn work() -> Result<(), str> needs {{ Db }} {{\nmake()?\n{body}\n.Ok(())\n}}"), want);
}

/// A path for a new file, written as in Fire.
fn new_file(name: &str) -> (PathBuf, String) {
    let path = std::env::temp_dir().join(format!("fire-db-{}-{name}", std::process::id()));
    remove(&path);
    let text = path.to_str().unwrap().replace('\\', "/");
    (path, text)
}

fn remove(path: &std::path::Path) {
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{end}", path.display()));
    }
}

#[test]
fn values_come_back() {
    with(
        "let id = insert(\"rows\", NewRow { ..row(\"Ada\"), age: some(36), kind: .Late(3), tags: [\"a\\\"b\", \"\"] })?
         insert(\"rows\", NewRow { ..row(\"it's; drop table rows --\"), good: false })?
         let all: [Row] = find(\"select * from rows order by id\")?
         print(all[id - 1])
         print(all[1].name)
         print(\"${all[1].age} ${all[1].kind} ${all[1].good} ${all[1].data.to_str()}\")
         let names: [str] = find(\"select name from rows where good order by id\")?
         print(names)
         let sum: int? = find_one(\"select sum(age) from rows where id > ${1}\")?
         print(sum)
         let row: Row? = find_one(\"select * from rows where id = ${2}\")?
         let gone: Row? = find_one(\"select * from rows where id = ${3}\")?
         print(\"${row.map(r => r.name)} ${gone}\")
         let any: [[str: Json]] = find(\"select id, name, age from rows where id = ${1}\")?
         print(any)",
        "Row { id: 1, name: \"Ada\", age: some(36), kind: Kind.Late(3), tags: [\"a\\\"b\", \"\"], good: true, size: 1.5, data: bytes(c3a9) }
it's; drop table rows --
none Kind.Open false some(\"é\")
[\"Ada\"]
none
some(\"it's; drop table rows --\") none
[[\"age\": Json.Num(36.0), \"id\": Json.Num(1.0), \"name\": Json.Str(\"Ada\")]]",
    );
}

#[test]
fn values_in_sql() {
    with(
        "insert_all(\"rows\", [\"a\", \"b\", \"c\"].map(n => row(n)))?
         let ids: [int] = [1, 3, 9]
         let none_of_them: [str] = []
         let a: [str] = find(\"select name from rows where id in ${ids}\")?
         let b: [str] = find(\"select name from rows where id in (${ids}) and name <> ${\"a\"}\")?
         let c: [str] = find(\"select name from rows where name not in ${none_of_them} and kind = ${Kind.Open}\")?
         print(\"${a} ${b} ${c}\")
         let age: int? = none
         let d: [int] = find(\"select id from rows where age = ${age}\")?
         let e: [int] = find(\"select id from rows where age is ${age}\")?
         print(\"${d} ${e}\")
         let parts: [Sql] = [\"id > ${1}\", \"name like ${\"c\"} || '%'\"]
         let f: [int] = find(\"select ${sql_name(\"id\")} from rows where ${joined_sql(parts, \" and \")}\")?
         print(f)
         let g: [str] = find(\"select 'it''s ?' || ${1} -- a note\")?
         print(g)
         let h: [str] = find(raw_sql(\"select name from rows limit 1\"))?
         print(h)",
        "[\"a\", \"c\"] [\"c\"] [\"a\", \"b\", \"c\"]\n[] [1, 2, 3]\n[3]\n[\"it's ?1\"]\n[\"a\"]",
    );
}

#[test]
fn changes() {
    with(
        "print(insert(\"rows\", row(\"a\"))?)
         print(insert(\"rows\", row(\"b\"))?)
         print(insert(\"rows\", row(\"a\")))
         print(Db.run(\"update rows set age = ${5}\")?)
         let one: Row? = find_one(\"select * from rows where name = 'b'\")?
         match one { some(r) => print(update(\"rows\", Row { ..r, name: \"B\", age: none })?), none => print(\"lost\") }
         print(update(\"rows\", [\"id\": 9, \"age\": 1])?)
         let names: [str] = find(\"insert into rows (name, kind, tags, good, size, data) values ('c', 'Open', '[]', 1, 1, x'00') returning name || id\")?
         print(names)
         print(Db.run(\"delete from rows where name <> 'B'; ; delete from rows where id = ${2};\")?.count)
         print(Db.run(\"create trigger t after insert on rows begin update rows set age = 1 where id = new.id; delete from rows where id = 0; end; insert into rows (name, kind, tags, good, size, data) values (${\"d\"}, 'Open', '[]', 1, 1, ${\"\".to_bytes()})\")?.id)
         let ages: [int?] = find(\"select age from rows\")?
         print(ages)",
        "1\n2\nResult.Err(\"UNIQUE constraint failed: rows.name\")\nChanges { count: 2, id: 2 }\ntrue\nfalse\n[\"c3\"]\n3\n1\n[some(1)]",
    );
}

#[test]
fn transactions() {
    with(
        "let count = () => {
             let n: Result<int?, str> = find_one(\"select count(*) from rows\")
             n
         }
         let bad: Result<int, str> = transaction(() => {
             insert(\"rows\", row(\"a\"))?
             insert(\"rows\", row(\"a\"))?
             .Ok(1)
         })
         print(\"${bad} ${count()}\")
         let good = transaction(() => {
             insert(\"rows\", row(\"a\"))?
             let inner: Result<int, str> = transaction(() => {
                 insert(\"rows\", row(\"b\"))?
                 .Err(\"no\")
             })
             insert(\"rows\", row(\"c\"))?
             .Ok(inner)
         })
         print(\"${good} ${count()}\")
         print(insert_all(\"rows\", [row(\"d\"), row(\"e\"), row(\"c\")]))
         print(count())",
        "Result.Err(\"UNIQUE constraint failed: rows.name\") Result.Ok(some(0))
Result.Ok(Result.Err(\"no\")) Result.Ok(some(2))
Result.Err(\"UNIQUE constraint failed: rows.name\")
Result.Ok(some(2))",
    );
}

#[test]
fn mistakes_while_running() {
    with(
        "insert(\"rows\", row(\"a\"))?
         let table = \"rows\"
         let a: Result<[int], str> = find(\"select age from ${sql_name(table)}\")
         let b: Result<[Kind], str> = find(\"select 'Gone'\")
         let c: Result<[bool], str> = find(\"select 7\")
         let d: Result<[int], str> = find(raw_sql(\"select 1; select 2\"))
         let e: Result<[int], str> = find(raw_sql(\"delete from rows\"))
         let f = Db.run(raw_sql(\"select 1\"))
         let g = Db.run(raw_sql(\"select ?\"))
         let h = insert(\"rows\", [\"size\": (0.0 - 1.0).sqrt()])
         let i = update(\"rows\", [\"size\": 1.0])
         let all = [\"${a}\", \"${b}\", \"${c}\", \"${d}\", \"${e}\", \"${f}\", \"${g}\", \"${h}\", \"${i}\"]
         for x in all { print(x.replace(\"\\\"\", \"\")) }",
        "Result.Err(expected a whole number, found NULL in the column `age` of row 1; make the type optional, with `?`)
Result.Err(`Kind` has no variant \\Gone\\, which is in the column `'Gone'` of row 1)
Result.Err(expected a bool, which is 0 or 1, found a whole number in the column `7` of row 1)
Result.Err(this should be one SQL command, not 2)
Result.Err(this SQL gives no rows: use `Db.run`, or add `returning id`)
Result.Err(`Db.run` would lose the rows of this SQL: use `find`)
Result.Err(`Db.run` would lose the rows of this SQL: use `find`)
Result.Err(a database can't hold a float that isn't a number)
Result.Err(`update` finds the row by its field `id`, and this has none)",
    );
    // Without `Fs`, SQL can't reach files either.
    with(
        "print(Db.run(\"attach ${\"fire-test-x.db\"} as other\"))
         print(Db.run(\"vacuum into ${\"fire-test-x.db\"}\"))
         print(Db.run(\"vacuum\"))",
        "Result.Err(\"a database in memory can't reach files\")\nResult.Err(\"a database in memory can't reach files\")\nResult.Ok(Changes { count: 0, id: 0 })",
    );
}

#[test]
fn mistakes_before_running() {
    wrong("Db.run(\"insrt into rows values (1)\")?", "mistake in this SQL: near \"insrt\": syntax error");
    wrong("Db.run(\"update rows set agee = 1\")?", "mistake in this SQL: no such column: agee");
    wrong("Db.run(\"insert into rows (agee) values (1)\")?", "mistake in this SQL: table rows has no column named agee");
    wrong("let r: [Row] = find(\"select id, name from rows\")?", "`Row` needs a column `kind`, but this SQL gives `id`, `name`");
    wrong("let r: [Row] = find(\"select a.*, b.id from rows a, rows b\")?", "two columns with the name `id`");
    wrong("let r: [int] = find(\"select id, name from rows\")?", "this SQL gives 2 columns");
    wrong("Db.run(\"select * from rows\")?", "use `find`");
    wrong("let r: [int] = find(\"delete from rows\")?", "use `Db.run`");
    wrong("let r: [int] = find(\"select id from rows where name = '${\"a\"}'\")?", "a value in SQL needs no quotes around it");
    wrong("let t = \"rows\"\nlet r: [int] = find(\"select id from ${t}\")?", "${sql_name(name)}");
    wrong("let r = find(\"select id from rows\")?", "let users: [User] = find(");
    wrong("Db.query(\"select id from rows\")?", "= find(\"select * from users");
    wrong("Db.execute(\"delete from rows\")?", "write `Db.run(");
    wrong("Db.run(\"delete from rows where id = ${parse_result()}\")?\n.Ok(())\n}\nfn parse_result() -> Result<int, str> {\n.Ok(1)\n}\nfn other() -> Result<(), str> {", "take the value out first");
    rejects("import \"sqlite3\"\nfn main() { }", "write `import \"database\"`");
    rejects("fn main() { provide { Database(\"x\") } { } }", "`import \"database\"`");
    rejects("import \"database\"\nfn main() { provide { Database(\"x\") } { } }", "Fs");

    // What can't be known for certain is left alone.
    let (ok, _, err) = on(
        "check",
        "import \"database\"\nfn f(a: str) -> Result<[int], str> needs { Db } {\nDb.run(\"update other set x = 1\")?\nDb.run(raw_sql(a))?\nfind(\"select x from other where y in ${[1]}\")\n}",
    );
    assert!(ok, "{err}");
}

#[test]
fn in_a_file() {
    let (path, text) = new_file("own.db");
    let code = |body: &str| {
        format!("import \"database\"\nfn work() -> Result<(), str> needs {{ Db }} {{\n{body}\n.Ok(())\n}}\nfn main() needs {{ Fs }} {{ provide {{ Database(\"{text}\") }} {{ print(work()) }} }}")
    };
    program(&code("Db.run(\"create table t (x integer); insert into t values (1), (2)\")?"), "Result.Ok(())");
    // It stops in a transaction, which leaves nothing behind.
    let (ok, _, err) = on("run", &code("let r: Result<int, str> = transaction(() => {\nDb.run(\"delete from t\")?\npanic(\"stop\")\n})"));
    assert!(!ok && err.contains("stop"), "{err}");
    program(&code("let xs: [int] = find(\"select x from t\")?\nprint(xs)\nlet mode: [str] = find(\"pragma journal_mode\")?\nprint(mode)"), "[1, 2]\n[\"wal\"]\nResult.Ok(())");
    assert!(!PathBuf::from(format!("{}-wal", path.display())).exists(), "it wasn't closed");

    // A copy, which keeps its own way of writing.
    let (copy, copy_text) = new_file("copy.db");
    program(&code(&format!("Db.run(\"vacuum into ${{\"{copy_text}\"}}\")?")), "Result.Ok(())");
    program(&code("let mode: [str] = find(\"pragma journal_mode\")?\nprint(mode)").replace(&text, &copy_text), "[\"delete\"]\nResult.Ok(())");

    // Things that can't be opened.
    let (other, other_text) = new_file("other.txt");
    std::fs::write(&other, "This is a letter and not a database. ".repeat(40)).unwrap();
    program(&code("Db.run(\"delete from t\")?").replace(&text, &other_text), &format!("Result.Err(\"{other_text} isn't a database\")"));
    assert!(std::fs::read_to_string(&other).unwrap().starts_with("This is a letter"));
    let missing = format!("{text}-folder/x.db");
    let (_, out, _) = on("run", &code("Db.run(\"delete from t\")?").replace(&text, &missing));
    assert!(out.contains("there's no folder"), "{out}");
    let mut may_read = std::fs::metadata(&copy).unwrap().permissions();
    may_read.set_readonly(true);
    std::fs::set_permissions(&copy, may_read.clone()).unwrap();
    let (_, out, _) = on("run", &code("Db.run(\"delete from t\")?").replace(&text, &copy_text));
    // Nothing is closed to the administrator of Linux, who runs the tests in some containers.
    let is_admin = cfg!(unix) && std::fs::OpenOptions::new().append(true).open(&copy).is_ok();
    assert!(is_admin || out.contains("it may only be read"), "{out}");
    #[allow(clippy::permissions_set_readonly_false)]
    may_read.set_readonly(false);
    std::fs::set_permissions(&copy, may_read).unwrap();
    for p in [&path, &copy, &other] {
        remove(p);
    }
}

#[test]
fn in_tests() {
    // Two databases at once, and `Database` on `MemFs`, which is a new one for each `provide`.
    let (ok, out, err) = on(
        "test",
        "import \"database\"
fn put(x: int) -> Result<[int], str> needs { Db } {
    Db.run(\"create table if not exists t (x integer)\")?
    Db.run(\"insert into t values (${x})\")?
    find(\"select x from t order by x\")
}
test \"a\" {
    provide { MemFs } {
        provide { Database(\"a.db\") } { assert put(1) == .Ok([1]) }
        provide { Database(\"b.db\") } { assert put(2) == .Ok([2]) }
        provide { Database(\"a.db\") } { assert put(3) == .Ok([1, 3]) }
    }
}
test \"b\" { provide { MemFs } { provide { Database(\"a.db\") } { assert put(5) == .Ok([5]) } } }
test \"c\" { provide { MemDb } { assert put(6) == .Ok([6]) } }
test \"values\" (n: int, s: str, b: bool, xs: [int]) {
    provide { MemDb } {
        let r: Result<[str], str> = find(\"select ${n} || '|' || ${s}\")
        assert r == .Ok([\"${n}|${s}\"])
        let ys: Result<[[int]], str> = find(\"select ${xs}\")
        assert ys == .Ok([xs])
        let c: Result<[bool], str> = find(\"select ${b}\")
        assert c == .Ok([b])
    }
}",
    );
    assert!(ok, "{out}{err}");
    assert!(!std::path::Path::new("a.db").exists());
}

#[test]
fn more_of_sql() {
    with(
        "Db.run(\"create virtual table notes using fts5(title, body)\")?
         insert_all(\"notes\", [[\"title\": \"Tea\", \"body\": \"boil water\"], [\"title\": \"Bread\", \"body\": \"flour and water, then wait\"], [\"title\": \"Salt\", \"body\": \"none\"]])?
         let found: [str] = find(\"select title from notes where notes match ${\"water\"} order by title\")?
         print(found)
         insert(\"rows\", NewRow { ..row(\"a\"), tags: [\"x\", \"y\"] })?
         let tags: [str] = find(\"select value from rows, json_each(rows.tags) order by value desc\")?
         print(tags)
         let root: [float] = find(\"select sqrt(${16})\")?
         print(root)
         let sums: [[str: int]] = find(\"with recursive n(i) as (select 1 union all select i + 1 from n where i < 100) select sum(i) as total, count(*) as n from n\")?
         print(sums)",
        "[\"Bread\", \"Tea\"]\n[\"y\", \"x\"]\n[4.0]\n[[\"n\": 100, \"total\": 5050]]",
    );
}
