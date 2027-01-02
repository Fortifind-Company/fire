//! The libraries that come with K++ for everyday work. The answers here were compared with those of
//! Python's libraries.

mod common;

use common::*;
use std::time::Instant;

const ALL: [&str; 14] = ["desktop", "memory", "python", "database", "ui", "crypto", "learn", "dates", "patterns", "csv", "math", "collections", "text", "terminal"];

/// `main` with these libraries prints exactly these lines.
fn with(libraries: &[&str], body: &str, want: &str) {
    let imports: String = libraries.iter().map(|l| format!("import \"{l}\"\n")).collect();
    program(&format!("{imports}fn main() {{\n{body}\n}}"), want);
}

#[test]
fn together() {
    // Their names must differ from each other.
    with(&ALL, "print(\"fine\")", "fine");
    // A program's own names come first, and the library goes on with its own ones.
    program(
        "import \"math\"\nimport \"text\"\nfn total(xs: [int]) -> int { xs.fold(0, (t, x) => t + x) }\nfn words(n: int) -> int { n }
struct Trend { up: bool }
         fn main() {\nprint(total([1, 2]))\nprint(words(4))\nprint(mean([1.0, 2.0]) ?? 0.0)\nprint(Trend { up: true })\nprint(fit_line([0.0, 1.0], [1.0, 3.0]).map(t => t.slope))\nprint(wrapped(\"a b c\", 3))\n}",
        "3\n4\n1.5\nTrend { up: true }\nsome(2.0)\na b\nc",
    );
}

#[test]
fn dates() {
    let day = |body: &str, want: &str| with(&["dates"], &format!("let d = date(2026, 12, 31) ?? panic(\"none\")\n{body}"), want);
    day("print(\"${d.iso()} ${d.weekday()} ${d.weekday_name()} ${d.week_number()} ${d.day_of_year()}\")", "2026-12-31 4 Thursday 53 365");
    day("print(\"${d.plus_days(1).iso()} ${d.plus_days(-365).iso()} ${d.plus_months(2).iso()} ${d.plus_years(1).iso()}\")", "2027-01-01 2025-12-31 2027-02-28 2027-12-31");
    day("print(d.format_date(\"ddd D MMM YY [YY] DD.MM.YYYY\"))", "Thu 31 Dec 26 YY 31.12.2026");
    day("print(date(2000, 2, 29).map(b => \"${b.years_until(d)} ${b.days_until(d)}\"))", "some(\"26 9802\")");
    with(&["dates"], "print(\"${date(2027, 2, 29).is_none()} ${date(2028, 2, 29).is_some()} ${date(1900, 2, 29).is_none()} ${read_date(\"2026-13-01\").is_none()} ${read_date(\"today\").is_none()}\")", "true true true true true");
    with(
        &["dates"],
        "let m = read_time(\"2026-12-31T23:59:58+02:00\") ?? panic(\"none\")\nprint(m.iso_time())\nprint(m.plus_seconds(7202).format_time(\"HH:mm:ss D MMMM\"))\nprint(moment_of_ms(m.to_ms()) == m)\nprint(time_words(93784000))",
        "2026-12-31T21:59:58Z\n00:00:00 1 January\ntrue\n1 day 2 h",
    );
    let (ok, out, err) = on("test", "import \"dates\"\ntest \"now\" { provide { FixedClock(86400000) } {\nassert today().iso() == \"1970-01-02\"\nassert now().iso_time() == \"1970-01-02T00:00:00Z\"\n} }");
    assert!(ok, "{out}{err}");
}

#[test]
fn patterns() {
    let all = |form: &str, text: &str, want: &str| {
        with(&["patterns"], &format!("print(pattern(\"{form}\").all_in(\"{text}\").map(m => m.text))"), want);
    };
    all("a+", "baaca", "[\"aa\", \"a\"]");
    all("a+?", "baaca", "[\"a\", \"a\", \"a\"]");
    all("ab|a", "aab", "[\"a\", \"ab\"]");
    all("[^a-c\\\\s]{2,}", "abxyz 12c", "[\"xyz\", \"12\"]");
    all("\\\\bé\\\\w*", "été é1 aé", "[\"été\", \"é1\"]");
    all("\\\\w+", "ɛyɛ, 中文 привет_1 €5", "[\"ɛyɛ\", \"中文\", \"привет_1\", \"5\"]");
    all("[^\\\\W\\\\d]+", "a1é€", "[\"a\", \"é\"]");
    all("(?i)fire", "Fire FIRE fir", "[\"Fire\", \"FIRE\"]");
    all("(?m)^\\\\w+$", "one\\ntwo 2\\nsix", "[\"one\", \"six\"]");
    all("x*", "axx", "[\"\", \"xx\", \"\"]");
    with(
        &["patterns"],
        "let p = pattern(\"(\\\\d+)-(?<name>[a-z]+)?\")
         for m in p.all_in(\"12-ab, é 7-\") { print(\"${m.start} ${m.end} ${m.groups} ${m.names}\") }
         print(p.replace_in(\"12-ab\", \"\\$name:\\$1é\\$\\$\"))
         print(p.replace_each(\"12-ab!\", m => m.text.upper()))
         print(\"${p.fits(\"1-a\")} ${p.fits(\"1-a!\")} ${p.is_in(\"1-a!\")} ${p.is_in(\"-\")}\")
         print(pattern(\"[,;] *\").split_text(\"a, b;c\"))
         match read_pattern(\"(a\") { .Ok(_) => print(\"ok\"), .Err(why) => print(why) }",
        "0 5 [\"12-ab\", \"12\", \"ab\"] [\"name\": \"ab\"]\n9 11 [\"7-\", \"7\", \"\"] [\"name\": \"\"]\nab:12é$\n12-AB!\ntrue false true false\n[\"a\", \"b\", \"c\"]\na `(` is never closed",
    );
}

#[test]
fn patterns_end_soon() {
    // Engines that try one way after the other need years for these. This takes a second or two,
    // but much longer while all other tests run too.
    let start = Instant::now();
    with(
        &["patterns"],
        "print(pattern(\"(a+)+b\").is_in(\"a\".repeat(5000)))\nprint(pattern(\"(a|aa)+$\").fits(\"a\".repeat(5000) + \"!\"))\nprint(pattern(\"(x+x+)+y\").first_in(\"x\".repeat(3000)).is_none())",
        "false\nfalse\ntrue",
    );
    assert!(start.elapsed().as_secs() < 120, "{:?}", start.elapsed());
}

#[test]
fn csv() {
    with(
        &["csv"],
        "print(read_csv(\"a,\\\"b, \\\"\\\"c\\\"\\\"\\\"\\r\\n\\n\\\"\\\"\\n1,\\\"2\\n3\\\"\"))
         print(read_table(\"name;price\\ntea;2\"))
         print(read_table_with(\"name;price\\ntea;2\", \";\"))
         print(to_csv([[\"a\", \"b,c\"], [\"\", \"say \\\"hi\\\"\"]]))
         print(read_csv(\"a,\\\"b\"))",
        "Result.Ok([[\"a\", \"b, \\\"c\\\"\"], [\"\"], [\"1\", \"2\\n3\"]])\nResult.Ok([[\"name;price\": \"tea;2\"]])\nResult.Ok([[\"name\": \"tea\", \"price\": \"2\"]])\na,\"b,c\"\n,\"say \"\"hi\"\"\"\n\nResult.Err(\"line 1: a quote is opened but never closed\")",
    );
}

#[test]
fn math() {
    with(
        &["math"],
        "let xs = [2.0, 4.0, 4.0, 5.0]
         print(\"${mean(xs)} ${median(xs)} ${percentile(xs, 25.0)} ${round_to(deviation(xs) ?? 0.0, 4)} ${mean([]).is_none()}\")
         print(\"${gcd(-12, 18)} ${lcm(4, 6)} ${power(2, 62)} ${power_rest(3, 1000000, 1000000007)} ${combinations(60, 30)} ${factorial(20)}\")
         print(\"${prime_factors(84)} ${primes_below(20)} ${is_prime(9223372036854775783)} ${is_prime(3215031751)}\")
         print(\"${solve([[2.0, 1.0], [1.0, 3.0]], [5.0, 10.0])} ${solve([[1.0, 1.0], [2.0, 2.0]], [1.0, 2.0])}\")
         print(\"${round_to(find_zero(x => x * x - 2.0, 0.0, 2.0) ?? 0.0, 6)} ${round_to(area_below(x => x * x, 0.0, 3.0), 6)}\")",
        "some(3.75) some(4.0) some(3.5) 1.2583 true\n6 12 4611686018427387904 64935414 118264581564861424 2432902008176640000\n[2, 2, 3, 7] [2, 3, 5, 7, 11, 13, 17, 19] true false\nsome([1.0, 3.0]) none\n1.414214 9.0",
    );
}

#[test]
fn collections() {
    with(
        &["collections"],
        "let s = set([3, 1, 3])
         print(\"${s.items()} ${s.with(2).count()} ${s.without(3).items()} ${s.has(3)} ${s.union(set([9])).items()} ${s.shared(set([1, 9])).items()} ${s.except(set([1])).items()} ${set([1]).is_part_of(s)}\")
         let mut q = queue([\"a\", \"b\"]).add_with(\"soon\", -1.0).add(\"c\").add_with(\"late\", 5.0)
         let mut order: [str] = []
         while q.left_in() > 0 {
             order.push(q.first() ?? \"\")
             q = q.rest()
         }
         print(order)
         print(\"${unique([2, 1, 2])} ${counts([\"x\", \"y\", \"x\"])} ${chunks([1, 2, 3], 2)} ${group_by([1, 2, 3], x => x % 2)} ${both_with([1, 2], [3, 4], (a, b) => a * b)} ${position_of([5, 6], 6)}\")
         print(\"${take([1, 2, 3], 2)} ${take([1], 5)} ${take([1], -1)} ${skip([1, 2, 3], 2)} ${skip([1], 5)} ${skip([1], -1)}\")
         let roads = [\"home\": [\"shop\": 2.0, \"park\": 5.0], \"shop\": [\"park\": 1.0]]
         print(\"${shortest_way(roads, \"home\", \"park\")} ${shortest_way(roads, \"park\", \"home\")}\")
         print(in_order([\"cake\": [\"eggs\", \"oven\"], \"oven\": [\"power\"]]))
         print(in_order([\"a\": [\"b\"], \"b\": [\"a\"]]))",
        "[1, 3] 3 [1] true [1, 3, 9] [1] [3] true\n[\"soon\", \"a\", \"b\", \"c\", \"late\"]\n[2, 1] [\"x\": 2, \"y\": 1] [[1, 2], [3]] [0: [2], 1: [1, 3]] [3, 8] some(1)\n[1, 2] [1] [] [3] [] [1]\nsome(Way { stops: [\"home\", \"shop\", \"park\"], length: 3.0 }) none\nResult.Ok([\"eggs\", \"power\", \"oven\", \"cake\"])\nResult.Err(\"a needs itself, or something that does\")",
    );
}

#[test]
fn text() {
    with(
        &["text"],
        "print(\"[${pad_left(\"é\", 3)}] [${pad_right(\"ab\", 3)}] [${centered(\"a\", 4)}] [${pad_left(\"long\", 2)}] [${shortened(\"a long text\", 6)}]\")
         print(wrapped(\"one two three\", 7))
         print(\"${words(\" a  b\\nc \")} ${title_case(\"hello world\")} ${capitalized(\"été\")} ${slug(\"Hello, World! 2\")} ${count_of(\"banana\", \"an\")}\")
         print(\"${before(\"a=b=c\", \"=\")} ${after(\"a=b=c\", \"=\")} ${between(\"<b>x</b>\", \"<b>\", \"</b>\")} ${without_start(\"unfair\", \"un\")} ${without_end(\"a.txt\", \".txt\")}\")
         print(\"${edit_distance(\"kitten\", \"sitting\")} ${closest_word(\"prnt\", [\"print\", \"panic\"])} ${closest_word(\"zzzzzz\", [\"print\"])}\")
         print(\"${fixed(2.5, 2)} ${fixed(-0.001, 2)} ${fixed(0.999, 2)} ${fixed(-1234.5678, 1)} ${fixed(7.6, 0)} ${grouped(-1234567, \",\")} ${grouped(999, \",\")} ${size_words(1536)}\")",
        "[  é] [ab ] [ a  ] [long] [a lon…]\none two\nthree\n[\"a\", \"b\", \"c\"] Hello World Été hello-world-2 2\na b=c some(\"x\") fair a\n3 some(\"print\") none\n2.50 0.00 1.00 -1234.6 8 -1,234,567 999 1.5 KB",
    );
}

#[test]
fn terminal() {
    with(
        &["terminal"],
        "print(text_table([\"name\", \"price\"], [[\"tea\", \"2.50\"], [\"cake\", \"14.00\"]]))
         print(\"${progress_line(0.5, 10)} ${progress_line(7.0, 4)}\")
         print(\"x\".paint(.Red).len())
         let given = read_options([\"a.txt\", \"--size=3\", \"--loud\", \"b\"], [\"loud\"], [\"size\"])
         match given {
             .Ok(o) => print(\"${o.words} ${o.option(\"size\")} ${o.is_on(\"loud\")} ${o.option(\"other\")}\")
             .Err(why) => print(why)
         }
         match read_options([\"--siez\", \"3\"], [\"loud\"], [\"size\"]) { .Ok(_) => print(\"ok\"), .Err(why) => print(why) }",
        "name  price\n----  -----\ntea    2.50\ncake  14.00\n#####-----  50% #### 100%\n10\n[\"a.txt\", \"b\"] some(\"3\") true none\nthere is no option --siez; there are: --loud --size",
    );
    let code = "import \"terminal\"\nfn ask() -> str needs { Console } { \"${ask_person(\"Name?\")} ${confirm(\"Sure?\")} ${pick_from(\"Which?\", [\"tea\", \"cake\"])}\" }\ntest \"asks\" { provide { ScriptedConsole([\"Ada\", \"y\", \"2\"]) } { assert ask() == \"some(\\\"Ada\\\") true some(1)\" } }";
    let (ok, out, err) = on("test", code);
    assert!(ok, "{out}{err}");
}

#[test]
fn advice() {
    rejects("fn main() { print(mean([1.0])) }", "write `import \"math\"` at the top of the file");
    rejects("fn main() { print(\"a\".pad_left(3)) }", "write `import \"text\"` at the top of the file");
    rejects("fn f(d: Date) { }", "write `import \"dates\"`");
    rejects("fn f(s: Set<str>) { }", "write `import \"collections\"`");
    rejects("fn main() { print(set([1])) }", "write `import \"collections\"` and then `set([1, 2])`");
    rejects("fn main() { print([1].groupBy(x => x)) }", "list.group_by(x => ...)");
    rejects("fn main() { print([1].take(3)) }", "write `import \"collections\"` at the top of the file");
    rejects("import \"re\"\nfn main() { }", "write `import \"patterns\"`");
    rejects("import \"math.kpp\"\nfn main() { }", "write `import \"math\"`");
    rejects("import \"left-pad\"\nfn main() { }", "what comes with K++ is `ui`");
    rejects("import \"lib/shapes.fire\"\nfn main() { }", "`import \"lib/shapes.kpp\"`");
    let (_, _, err) = on("check", "import \"shapes.kpp\"\nfn main() { }");
    assert!(err.contains("can't import") && !err.contains("help"), "{err}");
}

/// A value moves on at the last use of its variable. That must never show, except in the time it takes.
#[test]
fn last_uses() {
    let shared = "struct Bag { items: [int], name: str }
        fn add(b: Bag, x: int) -> Bag {
            let mut out = b
            out.items.push(x)
            out
        }
        fn grown(xs: [int]) -> [int] {
            let mut out = xs
            out.push(out.len())
            out
        }\n";
    let shows = |body: &str, want: &str| program(&format!("{shared}fn main() {{\n{body}\n}}"), want);
    shows("let a = [1]\nlet b = grown(a)\nlet c = grown(a)\nprint(\"${a} ${b} ${c}\")", "[1] [1, 1] [1, 1]");
    shows("let a = [1]\nfor i in 0..3 { print(grown(a)) }", "[1, 1]\n[1, 1]\n[1, 1]");
    shows("let mut a = [1]\nfor i in 0..3 {\nif i == 1 { continue }\na = grown(a)\n}\nprint(a)", "[1, 1, 2]");
    shows("let mut a = [1]\nwhile true {\nlet b = grown(a)\nif b.len() > 3 { break }\na = b\n}\nprint(a)", "[1, 1, 2]");
    shows("let a = [1]\nlet f = (n: int) => grown(a).len() + n\nprint(\"${grown(a)} ${f(1)} ${f(1)}\")", "[1, 1] 3 3");
    shows("let a = Bag { items: [1], name: \"x\" }\nprint(\"${add(a, 2).items} ${add(a, 3).items} ${a.items}\")", "[1, 2] [1, 3] [1]");
    shows("let a = [1]\nlet pair = [grown(a), a, grown(a)]\nprint(pair)", "[[1, 1], [1], [1, 1]]");

    // Copying the list every time would take minutes here.
    let start = Instant::now();
    shows("let mut b = Bag { items: [], name: \"x\" }\nfor i in 0..400000 { b = b.add(i) }\nprint(b.items.len())", "400000");
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}
