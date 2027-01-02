# Fire for AI models

Fire is a small, fast language with types. It looks like Rust, but the rules below are different. You have not seen it before, so use only what the guide says.

These two pages are enough for most programs. Check every program: `fire check name.fire` finds mistakes and says what to write instead, `fire test name.fire` runs its tests, `fire run name.fire` runs `main`. If you have tools called `fire_check`, `fire_test` and `fire_run`, give them the text of the program.

## A whole program

```fire
// A comment. `//` never divides: 7 / 2 is 3.
struct Item { name: str, price: float, tags: [str] }

enum Size { Small, Large(int) }

fn total(items: [Item]) -> float {
    items.fold(0.0, (sum, item) => sum + item.price)   // the last expression is the result
}

fn describe(size: Size) -> str {
    match size {
        .Small => "small"
        .Large(n) => "large, ${n}"
    }
}

fn half(text: str) -> Result<int, str> {
    let n = parse_int(text) ?? 0            // parse_int gives `int?`; `??` says what to use instead of `none`
    if n % 2 == 1 { return .Err("odd: ${n}") }
    .Ok(n / 2)
}

fn main() {
    let mut items = [Item { name: "tea", price: 2.5, tags: ["hot"] }, Item { name: "cake", price: 4.0, tags: [] }]
    items[0].price = 3.0
    items.push(Item { ..items[1], name: "pie" })          // a changed copy
    print("total: ${total(items)}, ${describe(Size.Large(3))}")
    for i, item in items { print("${i}: ${item.name}") }
    print(items.filter(x => x.price > 3.5).map(x => x.name).join(", "))
    let dearest = items.sort_by(x => -x.price)            // largest first; `x => x.price` puts the smallest first
    print(dearest[0].name)

    let mut cheap: [str] = []                             // an empty list: `[]`
    for item in items { if item.price < 4.0 { cheap.push(item.name) } }

    let mut ages: [str: int] = [:]                        // an empty map: `[:]`
    for name in ["Bo", "Ada", "Bo"] { ages[name] = (ages.get(name) ?? 0) + 1 }
    for name, age in ages { print("${name}: ${age}") }    // sorted by key: Ada, then Bo

    let mut n = 0
    while n < 3 { n += 1 }
    for i in 0..n { print(i) }                            // 0 1 2
    match half("6") {
        .Ok(x) => print(x)
        .Err(why) => print("failed: ${why}")
    }
}

test "adds prices" { assert total([]) == 0.0 }
```

## Rules

- At the top level there are only functions, types, tests, imports, services and layers. No global variables, no `fn` inside a function. A test can call functions, but doesn't see the variables of `main`.
- `let x = 1` can't change, `let mut x = 1` can. Parameters can't change: copy one with `let mut y = x`.
- Everything is copied when assigned or passed. There are no references. A function that changes something returns it: `list = add(list, x)`.
- Types: `int` `float` `bool` `str`, list `[int]`, map `[str: int]`, maybe missing `int?`, function `fn(int) -> bool`, `Result<int, str>`. Write the types of parameters and results; `let` works them out.
- `int` and `float` never mix: `n.to_float() * 1.5`, `x.to_int()`.
- Text uses double quotes. `"${a + b}"` puts values in it; `{a}` without `$` is only text. `+` joins text with text, and `str(x)` turns a value into text. `print` takes one value.
- `if` and `match` give values: `let a = if x > 0 { 1 } else { 2 }`. Conditions are `bool`, with `&&` `||` `!`. `match` handles every case, and `_` the rest. A pattern is one value: no ranges, no `|`, no conditions.
- `x?` leaves the function early when `x` is `none` or an `.Err`. Its result must then be optional, or a `Result` with the same error type.
- Where an optional value is wanted, write `some(x)` or `none`.
- `x.area()` calls `fn area(x: Shape)`. There are no classes, `impl`, tuples, exceptions, `null`, `if let`, `loop`, `++`, `as`, macros or default parameters.
- A function value is `x => x * 2` or `(a, b) => a + b`. It can't change variables outside; use a `for` loop for that.
- `xs[i]` and `map[key]` stop the program when nothing is there. Indexes start at 0 and can't be negative.

## Methods

- text: `len()` `trim()` `upper()` `lower()` `contains(s)` `starts_with(s)` `ends_with(s)` `split(s)` `lines()` `replace(a, b)` `chars()` `slice(from, to)` `find(s) -> int?` `repeat(n)`
- list: `len()` `push(x)` `pop() -> T?` `contains(x)` `reverse()` `repeat(n)` `sort()` `sort_by(x => key)` `slice(from, to)` `min() -> T?` `max() -> T?` `map(f)` `filter(f)` `fold(start, (total, x) => ...)` `any(f)` `all(f)` `find(f) -> T?`, and `join(s)` for a list of text
- map: `len()` `has(key)` `get(key) -> V?` `remove(key) -> V?` `keys()` `values()`
- numbers: `to_float()` `to_int()` `abs()` `sqrt()` `pow(2.0)` `floor()` `ceil()` `round()`. The larger of two is `[a, b].max() ?? a`.
- maybe missing: `is_some()` `is_none()` `map(f)`

`push`, `pop` and `remove` change the value itself. The others, such as `sort` and `reverse`, give a new one. A character is a `str` of length 1. Functions: `print(x)` `str(x)` `parse_int(text) -> int?` `parse_float(text) -> float?` `range(0, 3)`, which is `[0, 1, 2]`.

## Files, time and input

These are services. A function that uses one says `needs`, and so does every function that calls it, up to `main`. `print` alone needs nothing.

```fire
fn greet() needs { Console, Clock } {
    let name = Console.read_line() ?? "nobody"
    print("Hello ${name}, it is ${Clock.now_ms()}")
}

fn main() needs { Console, Clock } { greet() }
```

Also `Fs.read_text(path) -> str?`, `Fs.write_text(path, text) -> bool`, `Random.int(1, 6)`, `Env.args()` and `Http.get(url) -> Result<str, str>`.

## Topics

`fire guide <topic>` tells more, `fire guide sort_by` finds where a word is explained, and `fire guide all` gives everything. With tools, call `fire_guide` with a `topic`: `types` (your own, generic ones), `errors`, `methods` (all of them), `lists` (and maps), `services` (files, tests without real ones), `json`, `libraries` (what comes with Fire), `dates`, `patterns` (search in text), `csv`, `math`, `collections` (sets, queues), `text`, `terminal`, `database` (keep and find data, SQL), `native` (use libraries in C, C++, Rust and others), `python` (use its libraries), `pages` (websites and apps that look good, without HTML), `desktop` (apps with a window, menus and dialogs), `web` (servers and APIs), `ai` (ask AI models), `security`, `learning` (train models), `bits` (bytes, fast numbers), `cores` (use all processors), `tests` (tests, several files, making an `.exe`).

## Types of your own

`int` `float` `bool` `str` `bytes` `floats` `()`, `[int]` (list), `[str: int]` (map), `int?` (may be missing), `fn(int, str) -> bool`, `Result<int, str>`, and your own.

```fire
struct Stack<T> { items: [T] }

fn push_on<T>(stack: Stack<T>, item: T) -> Stack<T> {
    let mut next = stack
    next.items.push(item)
    next
}

// `T: Ord` allows `<` and sorting. `T: Num` allows arithmetic too.
fn largest<T: Ord>(items: [T]) -> T? { items.max() }

// Types can contain themselves.
enum Tree { Leaf, Node(Tree, int, Tree) }

fn sum(tree: Tree) -> int {
    match tree {
        .Leaf => 0
        .Node(left, n, right) => sum(left) + n + sum(right)
    }
}

fn main() {
    print(push_on(Stack { items: [1] }, 2).items)
    print(largest(["a", "c", "b"]) ?? "nothing")
    print(sum(.Node(.Leaf, 3, .Leaf)))
}
```

Make an enum value with `Tree.Leaf`, or `.Leaf` where the type is known. `match` must handle every case; `_` handles the rest. Patterns can be numbers, text, `true`, `none`, `some(x)` and `.Variant(a, b)`, also inside each other. Structs can't be taken apart in a pattern.

## Errors and missing values

```fire
fn first_word(text: str) -> str? {
    text.split(" ").find(w => w != "")
}

fn half(text: str) -> Result<int, str> {
    let n = match parse_int(text) {
        some(n) => n
        none => return .Err("not a number: ${text}")
    }
    if n % 2 == 1 { return .Err("odd") }
    .Ok(n / 2)
}

fn quarter(text: str) -> Result<int, str> {
    let h = half(text)?          // returns early with the error
    half(str(h))
}

fn main() {
    print(first_word("  hi there") ?? "empty")
    match quarter("12") {
        .Ok(n) => print("got ${n}")
        .Err(why) => print("failed: ${why}")
    }
}
```

Where an optional value is wanted, write `some(x)` or `none`; a plain `x` is an error. `?` can be used inside a longer expression, as in `half(text)? + 1`. `??` comes before comparisons: `x ?? 0 == 2` is `(x ?? 0) == 2`.

`?` works on optional values in functions that return an optional value, and on a `Result` in functions that return a `Result` with the same error type.

## Methods, all of them

- `str`: `len()` `trim()` `upper()` `lower()` `contains(s)` `starts_with(s)` `ends_with(s)` `split(s)` `lines()` `replace(from, to)` `chars() -> [str]` `slice(from, to)` `find(s) -> int?` `repeat(n)` `to_bytes()` `from_hex() -> bytes?` `from_base64() -> bytes?`
- list: `len()` `push(x)` `pop() -> T?` `contains(x)` `reverse()` `repeat(n)` (`[0].repeat(5)` is five zeros) `sort()` `sort_by(x => key)` `slice(from, to)` `min() -> T?` `max() -> T?` `map(f)` `parallel_map(f)` `filter(f)` `fold(start, (total, x) => ...)` `any(f)` `all(f)` `find(f) -> T?`, `join(s)` for lists of text, `to_bytes()` for lists of `int` and `to_floats()` for lists of `float`
- map: `len()` `has(key)` `get(key) -> V?` `remove(key) -> V?` `keys()` `values()`
- `bytes`: `len()` `push(n)` `slice(from, to)` `find(b) -> int?` `to_str() -> str?` `hex()` `base64()` `to_list()`. `floats`: `len()` `push(x)` `slice(from, to)` `to_list()`
- `int`: `to_float()` `abs()` `hex()` `count_ones()` `wrap_add(n)` `wrap_sub(n)` `wrap_mul(n)`. `float`: `to_int()` `sqrt()` `floor()` `round()` `abs()` (the last three give a `float`), `pow(y)` `exp()` `ln()` `sin()` `cos()` `tan()` `asin()` `acos()` `atan()` `atan2(x)` `tanh()` `ceil()`
- optional: `is_some()` `is_none()` `map(f)`

Only `push`, `pop` and `remove` change something. `reverse` and `sort` give a new list. `slice(from, to)` leaves out `to`, and both must be inside the text or list. A character is a `str` of length 1. For character codes use bytes: `"a".to_bytes()[0]` is `97`, and `[97].to_bytes().to_str()` is `some("a")`. `keys()` is sorted, and `sort_by` keeps the order of equal items. The larger of two numbers is `[a, b].max() ?? a`.

Functions: `print(x)` `str(x)` `panic(text)` `parse_int(text) -> int?` `parse_float(text) -> float?` `to_json(x) -> str` `from_json(text)` `range(from, to) -> [int]` `new_bytes(n)` `new_floats(n)`

## Lists and maps

```fire
fn main() {
    let mut xs: [int] = []        // an empty list needs its type
    xs.push(3)
    xs += [1, 2]
    xs[0] = 5
    print([0] + xs)               // + joins two lists
    print(xs.sort())              // [1, 2, 5]: a new list, `xs` stays as it was
    let last = xs.pop()           // some(2)
    print(last ?? 0)

    let mut ages: [str: int] = [:] // an empty map
    ages["Ada"] = 36
    ages["Ada"] += 1               // stops the program if the key is missing
    ages["Bo"] = (ages.get("Bo") ?? 0) + 1
    for name, age in ages { print("${name} is ${age}") } // sorted by key

    let mut grid = [[1, 2], [3, 4]] // a list of lists: [[int]]
    grid[1][0] = 9
    for row in grid { print(row) }

    for i in 0..3 { print(i) }     // 0 1 2, and `0..=3` includes 3
    let mut n = 10
    while n > 0 { n -= 3 }
}
```

`xs[i]` and `map[key]` stop the program when there is nothing there. Check `xs.len()`, or use `map.get(key)`, which gives an optional value. Indexes can't be negative. Ranges like `0..3` only work in `for`; `range(0, 3)` is the list `[0, 1, 2]`.

## Services: files, time, the terminal and tests without them

A function that uses a service says so with `needs`, and so does every function that calls it. `main` gets the real ones. Tests put a layer in their place.

```fire
fn save(name: str) -> bool needs { Fs, Clock } {
    Fs.write_text("${name}.txt", "saved at ${Clock.now_ms()}")
}

fn main() needs { Fs, Clock, Console } {
    Console.write("Your name? ")
    let name = Console.read_line() ?? "nobody"
    if save(name) { print("done") }
}

// Your own service, and a layer that provides it.
service Log { fn add(line: str) -> int }

layer MemoryLog(start: int): Log {
    let mut count = start
    fn add(line: str) -> int {
        count += 1
        count
    }
}

test "saves the time" {
    provide { MemFs, FixedClock(5) } {
        assert save("ada")
        assert Fs.read_text("ada.txt") == some("saved at 5")
    }
}

test "counts lines" {
    provide { MemoryLog(10) } { assert Log.add("x") == 11 }
}
```

| Service | Functions | Layer for tests |
|---|---|---|
| `Console` | `write(text)` `read_line() -> str?` | `ScriptedConsole(lines)` |
| `Fs` | `read_text(path) -> str?` `write_text(path, text) -> bool` `append_text(path, text) -> bool` `read_bytes(path) -> bytes?` `write_bytes(path, data) -> bool` `list(folder) -> [str]?` `info(path) -> FileInfo?` `make_folder(path) -> bool` `move(from, to) -> bool` `copy(from, to) -> bool` `remove(path) -> bool` | `MemFs` |
| `Clock` | `now_ms() -> int` `sleep_ms(ms)` | `FixedClock(at)` |
| `Env` | `args() -> [str]` `get(name) -> str?` | `FixedEnv(args, vars)` |
| `Random` | `int(low, high) -> int`, both ends included | `SeededRandom(seed)` |
| `Http` | `get(url) -> Result<str, str>` `send(request) -> Result<Response, str>` | `FakeHttp(["https://a.com": "text"])` |
| `Server` | `listen(address, handle) -> Result<(), str>` | call `handle` yourself |
| `Window` | `show(width, height, handle) -> Result<(), str>` | call `handle` yourself |
| `Desktop` | files, questions, notes, clipboard and the window itself: `fire guide desktop` | `FakeDesktop(["notes.txt", "yes"])` |
| `Process` | `run(program, args) -> Result<Output, str>` `run_in(folder, program, args, input) -> Result<Output, str>` | `FakeProcess(["git status": "clean"])` |
| `Net` | `connect(host, port, timeout_ms) -> Result<Connection, str>` `send(connection, data) -> Result<(), str>` `receive(connection, max, timeout_ms) -> Result<bytes, str>` `close(connection)` `lookup(name) -> Result<[str], str>` | `FakeNet(["localhost:80": "hello"])` |
| `Ai` | `ask(question) -> Result<str, str>` `chat(messages) -> Result<str, str>` | `FakeAi(answers)` |

`FileInfo { is_folder: bool, is_link: bool, size: int, changed_ms: int }`. `move` and `copy` never replace a file, and `remove` takes a file or an empty folder. `all_files(folder)` lists the files in all folders below. `Output { code: int, out: str, err: str }`; a program that ran but failed has a `code` other than 0. The arguments of `Process.run` go to the program as they are, without a shell.

`print` needs no service. A layer that uses other services says so: `layer FileLog: Log needs { Fs } { ... }`.

## JSON

`from_json` makes the type that is expected, and explains what is wrong with the text if it can't.

```fire
struct User { name: str, age: int, email: str?, tags: [str] }

fn read_user(text: str) -> Result<User, str> { from_json(text) }

fn main() {
    let user = User { name: "Ada", age: 36, email: none, tags: ["math"] }
    print(to_json(user))                // {"name":"Ada","age":36,"tags":["math"]}
    print(read_user(to_json(user)) == .Ok(user))
    print(read_user("{\"name\": \"Bo\"}")) // Result.Err("`age` is missing")

    // For JSON of an unknown form: Null, Bool(b), Num(x), Str(s), List(items), Map(fields).
    let any: Result<Json, str> = from_json("[1, \"two\"]")
    print(any)
}
```

Structs are objects. An optional field may be missing, and fields you didn't declare are ignored. A field that would be a keyword gets `_` at the end: `in_` is `"in"`. The type must be written down somewhere: in a `let`, a parameter or the result of the function. A function that reads any type says `fn load<T: Json>(text: str) -> Result<T, str> { from_json(text) }`.

## Libraries: what comes with Fire

Each needs its `import` at the top of the file. Their functions can be called like methods: `pad_left(text, 8)` or `text.pad_left(8)`. Nothing is changed in place: write `q = q.add(x)`.

| Import | For |
|---|---|
| `import "dates"` | days, times, the calendar |
| `import "patterns"` | finding parts of a text by their form (regular expressions) |
| `import "csv"` | tables from and for spreadsheets |
| `import "math"` | statistics, primes, equations |
| `import "collections"` | sets, queues, groups, shortest ways |
| `import "text"` | padding, wrapping, words, numbers with 2 places |
| `import "terminal"` | command line options, colors, tables, questions |
| `import "database"` | keeping data in a file, with SQL: topic `database` |
| `import "ui"` | pages and apps: topic `pages` |
| `import "python"` | using libraries of Python: topic `python` |
| `import "memory"` | addresses, for libraries in C: topic `native` |
| `import "crypto"` | passwords, encryption: topic `security` |
| `import "learn"` | training models: topic `learning` |

If you use a name from a library without its import, `fire check` says which one to add. Your own functions can have the same names.

## Dates and times

```fire
import "dates"

fn main() {
    let day = date(2026, 12, 31) ?? panic("no such day")
    print(day.iso())                                        // 2026-12-31
    print(day.plus_days(1).iso())                           // 2027-01-01. Also plus_months, plus_years
    print("${day.weekday_name()}, week ${day.week_number()}") // Thursday, week 53
    print(day.format_date("dddd, D MMMM YYYY"))             // Thursday, 31 December 2026
    match read_date("2027-03-01") {                         // none if the text is no real day
        some(d) => print(day.days_until(d))                 // 60
        none => print("not a date")
    }
}

test "today" {
    provide { FixedClock(86400000) } { assert today().iso() == "1970-01-02" }
}
```

- `Date { year: int, month: int, day: int }`: `date(year, month, day) -> Date?` `read_date(text) -> Date?` `today()` (needs `Clock`) `iso()` `plus_days(n)` `plus_months(n)` `plus_years(n)` `days_until(other)` `years_until(other)` (an age) `is_before(other)` `weekday()` (1 is Monday) `weekday_name()` `month_name()` `week_number()` `day_of_year()` `day_number()` (for sorting) `midnight()`, and `is_leap_year(year)` `days_in_month(year, month)`.
- `Moment { date: Date, hour: int, minute: int, second: int }`: `now()` (needs `Clock`) `read_time("2026-12-31T23:59:00Z") -> Moment?` `iso_time()` `plus_minutes(n)` `plus_seconds(n)` `seconds_until(other)` `to_ms()` `moment_of_ms(ms)`.
- `format_date(form)` for days and `format_time(form)` for moments, with `YYYY` `YY` `MMMM` `MMM` `MM` `M` `DD` `D` `dddd` `ddd` `HH` `H` `mm` `ss`, and text in `[ ]` as it is. `time_words(93784000)` is "1 day 2 h".

All times are in UTC. For a place that is 2 hours ahead: `now().plus_minutes(120)`.

## Patterns: find parts of a text

```fire
import "patterns"

fn main() {
    let time = pattern("(\\d+):(?<minutes>\\d\\d)")           // `\\` for each `\` of the pattern
    match time.first_in("from 9:30 to 17:05") {
        some(m) => print("${m.text} at ${m.start}: ${m.groups[1]} and ${m.names["minutes"]}") // 9:30 at 5: 9 and 30
        none => print("no time")
    }
    print(time.all_in("from 9:30 to 17:05").map(m => m.text)) // ["9:30", "17:05"]
    print(time.replace_in("at 9:30", "\$2 past \$1"))         // at 30 past 9
    print(pattern("[,;] *").split_text("a, b;c"))             // ["a", "b", "c"]
    print(pattern("[a-z]+@[a-z]+\\.com").fits("ada@fire.com")) // true: the whole text has this form
}
```

- `pattern(form)` stops the program if the form has a mistake; `read_pattern(form) -> Result<Pattern, str>` is for forms that people type.
- `p.is_in(text) -> bool` `p.fits(text) -> bool` `p.first_in(text) -> Match?` `p.all_in(text) -> [Match]` `p.replace_in(text, with)` `p.replace_each(text, m => m.text.upper())` `p.split_text(text)`
- `Match { text: str, start: int, end: int, groups: [str], names: [str: str] }`. `groups[0]` is the whole match, and a group that found nothing is `""`.
- Forms: `.` `[a-z]` `[^a-z]` `\\d` `\\w` (letters of all languages, digits and `_`) `\\s` `\\D` `\\W` `\\S` `\\b` `^` `$` `a|b` `( )` `(?: )` `(?<name> )` `*` `+` `?` `{2}` `{2,5}`, with `?` after them for as little as possible. At the start `(?i)` ignores case, and with `(?m)` `^` and `$` are for every line. There is no `(?= )` and no `\\1`.

## Csv: tables as text

```fire
import "csv"

fn main() {
    let text = "name,price\ntea,2.50\n\"cake, large\",4\n"
    match read_table(text) {
        .Ok(rows) => for row in rows { print("${row["name"]}: ${parse_float(row["price"]) ?? 0.0}") }
        .Err(why) => print(why)
    }
    print(to_csv([["a", "b"], ["say \"hi\"", "1,5"]]))
}
```

`read_csv(text) -> Result<[[str]], str>` gives all rows with their fields. `read_table(text) -> Result<[[str: str]], str>` takes the names of the columns from the first row. `to_csv(rows)` and `table_to_csv(["name", "price"], table)` go the other way. With another sign than a comma: `read_csv_with(text, ";")` `read_table_with(text, ";")` `to_csv_with(rows, ";")`. Files come from `Fs.read_text(path)`.

## Math

```fire
import "math"

fn main() {
    let xs = [2.0, 4.0, 4.0, 5.0]
    print(mean(xs) ?? 0.0)                         // 3.75: `none` for an empty list
    print(round_to(deviation(xs) ?? 0.0, 2))       // 1.26
    print(prime_factors(84))                       // [2, 2, 3, 7]
    print(solve([[2.0, 1.0], [1.0, 3.0]], [5.0, 10.0]) ?? []) // [1.0, 3.0]: 2x + y = 5 and x + 3y = 10
    print(find_zero(x => x * x - 9.0, 0.0, 10.0) ?? 0.0)      // 3.0
}
```

- For `[float]`: `total(xs)` `mean(xs) -> float?` `median(xs) -> float?` `percentile(xs, 90.0) -> float?` `variance(xs) -> float?` `deviation(xs) -> float?` (standard deviation of a sample) `correlation(xs, ys) -> float?` `fit_line(xs, ys) -> Trend?` with `slope` and `start`. Whole numbers: `xs.map(x => x.to_float())`.
- For `int`: `gcd(a, b)` `lcm(a, b)` `power(2, 10)` `power_rest(base, exponent, by)` `is_prime(n)` `primes_below(n)` `prime_factors(n)` `factorial(n)` `combinations(n, k)`.
- `clamp(x, low, high)` `round_to(x, 2)` `pi()` `e()` `to_radians(x)` `to_degrees(x)` `solve(table, right) -> [float]?` `find_zero(f, low, high) -> float?` `area_below(f, low, high)`.

## Collections: sets, queues, networks

```fire
import "collections"

fn main() {
    let mut seen = set(["tea", "cake"])
    seen = seen.with("tea").with("pie")
    print("${seen.items()} ${seen.has("pie")} ${seen.count()}") // ["cake", "pie", "tea"] true 3

    let mut jobs = queue(["wash"])            // first in, first out
    jobs = jobs.add("dry").add_with("fire!", -1.0) // lower ranks come first; `add` has rank 0
    while jobs.left_in() > 0 {
        print(jobs.first() ?? "")             // fire!, wash, dry
        jobs = jobs.rest()                    // the queue without the first one
    }

    print(group_by(["a", "bb", "c"], w => w.len()))      // [1: ["a", "c"], 2: ["bb"]]
    print(counts(["x", "y", "x"]))                       // ["x": 2, "y": 1]
    let roads = ["home": ["shop": 2.0, "park": 5.0], "shop": ["park": 1.0]]
    match shortest_way(roads, "home", "park") {
        some(way) => print("${way.stops} ${way.length}") // ["home", "shop", "park"] 3.0
        none => print("no way")
    }
}
```

- Sets: `set(list)` `has(x)` `with(x)` `without(x)` `items()` `count()` `union(b)` `shared(b)` (in both) `except(b)` `is_part_of(b)`. Their type is `Set<str>`.
- Queues: `queue(list)` `add(x)` `add_with(x, rank)` `first() -> T?` `first_rank() -> float?` `rest()` `left_in()`. Their type is `Queue<str>`.
- Lists: `take(xs, 3)` (the first 3, or fewer) `skip(xs, 3)` `unique(xs)` `counts(xs)` `most_common(xs, 3)` `group_by(xs, f)` `chunks(xs, 10)` `joined_lists(lists)` `both_with(a, b, (x, y) => x + y)` `position_of(xs, x) -> int?` `sorted_place(sorted, x)` `shuffled(xs)` and `pick_one(xs) -> T?` (both need `Random`).
- Networks: `shortest_way(links, from, to) -> Way?` and `in_order(["cake": ["eggs"]]) -> Result<[T], str>`, where everything comes after what it needs.

## Text helpers

```fire
import "text"

fn main() {
    print("${pad_right("tea", 8)}${pad_left(fixed(2.5, 2), 6)}") // tea       2.50
    print(words("  to be\nor not "))                       // ["to", "be", "or", "not"]
    print(between("<b>hot</b>", "<b>", "</b>") ?? "")      // hot
    print(slug("Hello, World!"))                           // hello-world
    print(grouped(1234567, ","))                           // 1,234,567
    print(closest_word("prnt", ["print", "panic"]) ?? "")  // print
}
```

`pad_left(text, width)` `pad_right(text, width)` `centered(text, width)` `shortened(text, width)` `wrapped(text, width)` `indented(text, "  ")` `words(text)` `capitalized(text)` `title_case(text)` `slug(text)` `count_of(text, part)` `before(text, sign)` `after(text, sign)` `between(text, from, to) -> str?` `without_start(text, start)` `without_end(text, end)` `edit_distance(a, b)` `closest_word(word, list) -> str?` `fixed(x, places)` `grouped(n, ",")` `size_words(bytes)`

## Terminal: programs for the command line

```fire
import "terminal"

// What `fire run greet.fire Ada --times 2 --loud` prints.
fn greet(args: [str]) -> Result<str, str> {
    let given = read_options(args, ["loud"], ["times"])?   // options without and with a value
    if given.words.len() == 0 { return .Err("say who") }
    let times = parse_int(given.option("times") ?? "1") ?? 1
    let text = "Hello ${given.words[0]}\n".repeat(times)
    .Ok(if given.is_on("loud") { text.upper() } else { text })
}

fn start() needs { Env } {
    match greet(Env.args()) {
        .Ok(text) => print(text)
        .Err(why) => print(why.paint(.Red))
    }
}

fn main() {
    print(text_table(["name", "price"], [["tea", "2.50"], ["cake", "14.00"]])) // numbers go to the right
    print(progress_line(0.5, 10))                          // #####-----  50%
}

test "options" { assert greet(["Ada", "--times", "2"]) == .Ok("Hello Ada\nHello Ada\n") }
```

- `text.paint(.Red)` (`.Green` `.Yellow` `.Blue` `.Violet` `.Cyan` `.Gray` `.Bold` `.Underlined`) `text_table(columns, rows)` `progress_line(part, width)`
- `read_options(args, switches, names) -> Result<Options, str>`, then `words` `is_on(name)` `option(name) -> str?`
- Questions need `Console`: `ask_person("Name?") -> str?` `confirm("Delete it?") -> bool` `pick_from("Which one?", ["tea", "cake"]) -> int?`

## Database: keep data and find it again

`import "database"` gives a program a SQLite database: one file, nothing to install. Use it for users, orders, messages and everything else that grows; for a few settings, `to_json` and a file are enough.

```fire
import "database"

enum Level { Basic, Gold }
struct NewUser { name: str, age: int?, level: Level, tags: [str] }
struct User { id: int, name: str, age: int?, level: Level, tags: [str] }

fn make_tables() -> Result<Changes, str> needs { Db } {
    Db.run("
        create table if not exists users (
            id integer primary key, name text not null unique, age integer, level text not null, tags text not null
        );
        create table if not exists orders (
            id integer primary key, user_id integer not null references users (id), cents integer not null
        );
        create index if not exists orders_of_user on orders (user_id);
    ")
}

// `${...}` in SQL is always a value and never a piece of SQL, so what people type in is safe here.
fn search(part: str, ids: [int]) -> Result<[User], str> needs { Db } {
    find("select * from users where name like '%' || ${part} || '%' and id in ${ids} order by name")
}

fn buy(user_id: int, prices: [int]) -> Result<int, str> needs { Db } {
    transaction(() => {                                     // all of it, or nothing if there is an error
        for cents in prices {
            Db.run("insert into orders (user_id, cents) values (${user_id}, ${cents})")?
        }
        let total: int? = find_one("select sum(cents) from orders where user_id = ${user_id}")?
        .Ok(total ?? 0)
    })
}

fn work() -> Result<(), str> needs { Db } {
    make_tables()?
    let id = insert("users", NewUser { name: "Ada", age: none, level: .Gold, tags: ["math"] })?
    let user: User? = find_one("select * from users where id = ${id}")?
    match user {
        some(u) => { update("users", User { ..u, age: some(36) })? }    // the row with this `id`
        none => print("nobody")
    }
    print(buy(id, [250, 1200])?)                            // 1450
    let changed = Db.run("delete from orders where cents < ${1000}")?
    print("${changed.count} removed")                       // 1 removed
    .Ok(())
}

fn start() needs { Fs } {
    provide { Database("shop.db") } {                       // the file is made if it isn't there
        match work() {
            .Ok(_) => print("done")
            .Err(why) => print(why)
        }
    }
}

test "finds users" {
    provide { MemDb } {                                     // an empty database, only in memory
        assert work() == .Ok(())
        assert search("AD", [1, 2]) == .Ok([User { id: 1, name: "Ada", age: some(36), level: .Gold, tags: ["math"] }])
    }
}
```

- `find(sql) -> Result<[T], str>` and `find_one(sql) -> Result<T?, str>` (the first row, or `none`, also for the `sum` of no rows) need the type of a row: `let users: [User] = find("...")?`. A struct takes the columns with the names of its fields. For one column write `[int]` or `[str]`, and for any columns `[[str: Json]]`.
- `Db.run(sql) -> Result<Changes, str>` is for everything else, and runs several commands with `;` between them. `Changes { count: int, id: int }` has the number of changed rows and the id of the last new one.
- `insert(table, row) -> Result<int, str>` gives the new id and leaves out fields that are `none`. `insert_all(table, rows)` is much faster for many. `update(table, row) -> Result<bool, str>` is false if no row has this `id`.
- `transaction(work)` can be inside another. Many changes in one transaction are also many times faster than one by one.
- In columns, `bool` is 0 or 1, a variant without values is its name as text, and lists, maps and structs are JSON, for `json_each` and `json_extract` in SQL. `bytes` and `floats` go into a `blob`.
- `where age = ${age}` never finds a missing value. If `age` may be `none`, write `where age is ${age}`.
- `fire check` compares the SQL with the tables that the program makes and with the fields of your structs.
- To build SQL from parts: `let part: Sql = "age > ${18}"`, then `find("select * from users where ${part}")`. `joined_sql(parts, " and ")` puts a `[Sql]` together. `sql_name(name)` is for the name of a table or column that is only known later, and `raw_sql(text)` for SQL from a file. Never use `raw_sql` for what people type in.
- Servers can use one `Database` around `Server.listen`. If a request stops with an error, its open transactions are undone.
- Full-text search is there too: `create virtual table notes using fts5(title, body)`, then `where notes match ${words} order by rank`.
- While a program runs, `shop.db-wal` and `shop.db-shm` belong to the file. Copy the database after the program has ended, or with `Db.run("vacuum into ${"copy.db"}")`. Several programs can use it at once, but writing is then much slower, so let one server write if there is a lot. After a power cut the last changes may be missing, but the file isn't damaged.

## Native: libraries in C, C++, Rust and other languages

Every library that offers functions in the way of C works: the ones of Windows or Linux, `.dll` and `.so` files of other projects, and your own in C, C++ or Rust. A service says what you need from it, with the types and the order that its documentation gives. Then its functions are called like all others.

```fire
service C from "c" {
    struct Time { second: i32, minute: i32, hour: i32, day: i32, month: i32, year: i32, others: [i32; 8] }
    struct Parts { whole: i32, rest: i32 }
    fn strlen(text: str) -> u64
    fn getenv(name: str) -> str?
    fn frexp(x: f64, exponent: mut i32) -> f64
    fn qsort(items: mut [i32], count: u64, size: u64, compare: fn(ref i32, ref i32) -> i32)
    fn strftime(to: mut bytes, room: u64, form: str, time: ref Time) -> u64
    fn divide(a: i32, b: i32) -> Parts = "div"             // another name than in the library
}

fn main() needs { C } {
    print(C.strlen("hello"))                    // 5
    print(C.getenv("NOT_SET") ?? "nothing")
    let mut exponent = 0
    let half = C.frexp(8.0, mut exponent)       // C changes `exponent`, so write `mut`
    print("${half} ${exponent}")                // 0.5 4
    let mut xs = [3, 1, 2]
    C.qsort(mut xs, xs.len(), 4, (a, b) => a - b)
    print(xs)                                   // [1, 2, 3]
    let mut time = c_zero(Time)                 // zeros everywhere
    time.year = 126
    time.day = 24
    let mut to = new_bytes(20)                  // room for C to write
    let n = C.strftime(mut to, 20, "%Y-%m-%d", time)
    print(to.slice(0, n).to_str())
    print(C.divide(17, 5).rest)                 // 2
}
```

| In C | In the service | In the program |
|---|---|---|
| `int`, `short`, `long long`, `unsigned`, `size_t`, `BOOL`, `DWORD` | `i32` `i16` `i64` `u32` `u64` `i32` `u32` | `int` |
| `float`, `double` | `f32`, `f64` | `float` |
| `bool` | `bool` | `bool` |
| `const char*`, `const wchar_t*` | `str`, `wstr` | `str` |
| `void*`, `HANDLE` | `Ptr` | `Ptr`, with its number in `p.address` |
| `const uint8_t*`, `const double*`, `const int*` with many items | `bytes`, `floats`, `[i32]` | the same, `[int]` |
| `uint8_t*` or `int*` that C fills | `mut bytes`, `mut [i32]` | give it the room: `new_bytes(256)` |
| `const Point*`, `Point*` that C fills, `Point` | `ref Point`, `mut Point`, `Point` | a `Point`, declared in the service |
| `int marks[3]` in a struct | `[i32; 3]` | `[int]` |
| `int (*f)(int, void*)` | `fn(i32, Ptr) -> i32` | any function value |
| may be `NULL` | `Ptr?` `str?` `ref Point?` `fn(i32)?` `(fn(i32) -> i32)?` | `none` |

- The name after `from`: `"kernel32"` and others of the system, `"mylib"` for a file next to the program, or a path from there like `"libs/mylib"`. `.dll` is added, or on Linux `lib` and `.so`, so the same program works on both. `"c"` is the library of C itself. `fire build` puts libraries that lie next to the program next to the app.
- `fire check` looks into the library and says which functions it doesn't have. It can't check the types, so take them from the documentation. When a wrong one makes a library crash, the error names the function.
- `c_size(Time)` is the size of a struct in C, and `c_zero(Time)` one with zeros in it. Many functions of Windows want the size in the first field.
- Functions with `...` in C, like `printf`, are declared with what you pass. Unions have no form: use `[u8; 16]`.
- C may keep function values for later, but may only call them on the same thread. In a long loop, make a function value once before it.
- In tools of AI apps, libraries only work after the person allowed them with `fire mcp --allow C`.
- `import "memory"` (and `needs { Memory }`) reads and writes at addresses: `p.text_at()` `p.wide_text_at()` `p.bytes_at(count)` `p.put_bytes(data)` `p.moved(8)` `p.is_null()` `null()`, `allocate(size)` and `p.release()`. `text_in(data)` and `wide_text_in(units)` give the text that C wrote into `mut bytes` or `mut [u16]`. When C returns a text that you must free, declare a `Ptr`, take `p.text_at()` and give it back with the function of that library.
- A struct at an address: `fn read_time(to: mut Time, from: Ptr, count: u64) -> Ptr = "memcpy"` in a service from `"c"`.
- Tests can use the real library with `provide { C } { ... }`, or a layer `layer Fake: C { ... }`. A layer isn't possible when a function has `mut`; then put a service of your own in between.

Your own library, in C++ and in Rust (`cl /O2 /LD fast.cpp`, on Linux `g++ -O2 -shared -fPIC -o libfast.so fast.cpp`, `rustc --crate-type cdylib -O fast.rs`), and there is more in `examples/native`. On Linux leave out `__declspec(dllexport)`:

```cpp
extern "C" __declspec(dllexport) int twice(int n) { return n * 2; }
```
```rust
#[unsafe(no_mangle)] pub extern "C" fn twice(n: i32) -> i32 { n * 2 }
```

Not tried yet, but made for the same: Go with `//export twice` and `-buildmode=c-shared`, Zig with `export fn`, C# with `[UnmanagedCallersOnly(EntryPoint = "twice")]` and `PublishAot`.

## Python: use its libraries

`import "python"` runs the Python that is installed on this computer inside your program. Everything from `pip install` works, such as numpy or pandas.

```
import "python"

struct Data { xs: [float] }
struct Numbers { mean: float, spread: float }

fn work() -> Result<Numbers, str> needs { Python } {
    py_run("
import statistics
def both(xs):
    return {'mean': statistics.mean(xs), 'spread': statistics.pstdev(xs)}
")?
    py_eval_with("both(xs)", Data { xs: [1.0, 2.0, 4.0] })
}

fn main() needs { Python } { print(work()) }
```

- `py_run(lines) -> Result<(), str>` runs lines. What they define stays for later calls.
- `py_eval(expression)` gives its value as the type that is expected: `let n: int = py_eval("max(3, 4)")?`. `py_eval_with(expression, struct)` has the fields of the struct as names. `py_set(name, value)` keeps a value.
- Pass values with `py_eval_with` or `py_set`, never by putting text into the code.
- Values travel as JSON: numbers, texts, lists, maps and structs. Arrays of numpy become lists, and tables of pandas maps.
- An active environment (`VIRTUAL_ENV`) comes first, then the Python in `PATH`, then the newest one. The app from `fire build` needs a Python on the other computer too.
- Libraries of JavaScript run in Node: `Process.run("node", ["-e", code])`, and `from_json` reads what they print.

## Pages and apps that look good

`import "ui"` gives you a design, animations and apps without HTML, CSS or JavaScript. Use it for everything that people look at. An app is a value, an `update` that changes it, and a `view` that shows it:

```fire
import "ui"

struct NewTask { name: str, urgent: bool }
struct State { tasks: [NewTask], search: str }
enum Msg { Add(NewTask), Remove(int), Search(str) }

fn update(state: State, msg: Msg) -> State {
    match msg {
        .Add(task) => State { ..state, tasks: state.tasks + [task] }
        .Remove(i) => State { ..state, tasks: state.tasks.slice(0, i) + state.tasks.slice(i + 1, state.tasks.len()) }
        .Search(text) => State { ..state, search: text }
    }
}

fn view(state: State) -> Page {
    let mut rows: [Ui] = []
    for i, task in state.tasks {
        if task.name.contains(state.search) {
            rows.push(item([text(task.name), icon_button(.Trash, "Remove ${task.name}", Msg.Remove(i))]).key(task.name))
        }
    }
    if rows.len() == 0 { rows.push(quiet("Nothing here yet.")) }
    page("Tasks", theme(.Meadow), [
        section("Tasks", [
            // The names of the fields are the names in the struct. The rest of the message is an example.
            form(Msg.Add(NewTask { name: "", urgent: false }), [field("Task", "name"), check("Urgent", "urgent", false), submit("Add")]),
            field("Search", "search").value(state.search).sends(Msg.Search("")),
            stack(rows)
        ])
    ])
}

fn start() needs { Server, Random } {
    let tasks = app(State { tasks: [], search: "" }, update, view)
    match Server.listen("localhost:8080", tasks) {
        .Ok(_) => {}
        .Err(why) => print(why)
    }
}

test "adds a task" {
    let state = update(State { tasks: [], search: "" }, .Add(NewTask { name: "tea", urgent: false }))
    assert shows(view(state), "tea")
}
```

- `app(start, update, view)` gives every visitor values of their own, until the program stops. `saved_app("file.json", start, update, view)` (needs `Fs` too) keeps one value for everybody in a file.
- For a desktop app, give `tasks` to `run_app` in place of `Server.listen`: see `fire guide desktop`.
- `fire new` lists programs to start with. `fire new dashboard` writes one into a file: `landing`, `dashboard`, `settings` or `editor`.
- A page without buttons that change something needs no app: `page_reply(200, page(...))` in any `handle`. `page_html(page)` gives the whole page as one HTML file.
- `update` and `view` may need services, for example to ask an AI model or read a file.

**Page:** `page(title, theme, blocks)`, then `.with_nav("Name", [link("Prices", "/prices")])` `.with_footer(blocks)` `.with_backdrop(.Glow)` (`.Embers` `.Stars` `.Waves` `.Plain`) `.with_icon("🔥")` `.with_about(text)` `.with_dark(theme(.Dusk))` (a second theme for computers that are set to dark, and `look_button("Dark")` in the bar switches) `.with_css(text)` `.with_script(text)`. In apps also `.every(1000, Msg.Tick)` and `.on_key("ArrowLeft", Msg.Left)`.

**Themes:** `theme(.Dusk)` (dark blue and orange) `.Paper` (light, serif, green) `.Bloom` (pink, round) `.Signal` (white, sharp, blue) `.Plum` (dark violet and yellow) `.Meadow` (dark green and lime) `.Aurora` (dark indigo and mint) `.Sand` (warm and light, serif) `.Night` and `.Day` (quiet, for desktop apps). Your own: `Theme { ..theme(.Paper), accent: "#b3261e", round: 12, motion: .Lively }`. The fields are `ground` `raised` `ink` `soft` `accent` `title_font` `text_font` `round` `motion` (`.Off` `.Calm` `.Lively`).

**Blocks:**
- Text: `heading(s)` `small_heading(s)` `text(s)` `lead(s)` `quiet(s)` `code(s)` `bullets([s])` `steps([s])` `quote(words, who)` `badge(s)` `ticker([s])`, and `line([Ui.Text("See "), link("this", url), bold("now")])`
- Layout: `section(title, blocks)` `row(blocks)` `stack(blocks)` `grid(blocks)` `split(left, right)` `band(blocks)` (a colored stripe) `panel(blocks)` `card(title, words)` `item(blocks)` (one line of a list)
- Larger: `hero(title, words, buttons)` `stat("98%", words)` `question(ask, answer)` `table(columns, rows)` `bars(names, values)` `progress(0.5, words)` `image(url, words)` `drawing(picture, words)` `icon(.Star)`
- For apps: `workspace(side, main)` (fills the window, with a panel at the side) `nav_button(icon, words, msg, is_on)` (for that panel, inside a `stack`) `toolbar(title, buttons)` `tabs(names, messages, on)` `trend("Income", "$15,080", 12.4)` (a number and its change in percent) `line_chart(names, values)` `person(name, about)` `notice(icon, words)` `nothing_yet(icon, title, words, buttons)` (in place of an empty list)
- For websites also `price(name, "$9", "a month", points, go("Buy", "/buy"))`
- Actions: `button(words, msg)` `icon_button(icon, words, msg)` `go(words, url)` (a link like a button) `submit(words)` `copy_button("Copy the code", text)` (puts the text on the clipboard). Add `.primary()` to the most important one, and `.off(condition)` to one that can't be used now.
- Fields: `field(label, name)` `long_field(label, name)` `choice(label, name, options)` `slider(label, name, low, high)` `check(label, name, on)` `toggle(label, about, name, on)` (a switch), with `.value(s)` `.kind("email")` `.optional()` `.limit(80)` `.example(s)`. In a `form`, or with `.sends(msg)`, which sends the message at every change with the new value as its last part.

**For any block:** `.reveal(.Up)` (`.Left` `.Right` `.Fade` `.Grow` `.Still`) says how it comes in when it is scrolled to, `.hover(.Lift)` (`.Glow` `.Tilt` `.Grow`) what it does under the mouse, and `.drift(0.3)` moves it slower than the page, for depth. `.key(name)` lets the items of a list glide when their order changes. `.id("prices")` is for links to `/#prices`, and `.announced()` reads changes to people who can't see them. `.css("max-width: 30rem")` `.class(name)` `.attr(name, value)` and `tag(name, blocks)` are for everything else.

Icons: `Arrow` `Back` `Check` `Cross` `Plus` `Minus` `Search` `Star` `Heart` `Bolt` `Flame` `Shield` `Lock` `Clock` `Calendar` `Mail` `Person` `Home` `Gear` `Chart` `Code` `Globe` `Play` `Pause` `Trash` `Pencil` `Download` `Sun` `Moon` `Cloud` `Warning` `Eye` `Copy`.

Text in blocks is always shown as it is, so it is safe with words from visitors; don't use `html_escape` with it. Animations stop by themselves for people who asked their computer for less motion. Buttons, fields and links work with the keyboard.

A program can draw: `Picture { width: 2, colors: ["#000000", "#ff8a3d"], points: [0, 1, 1, 0] }` has up to 256 colors and the number of one for every point, row by row. `drawing(picture, "words").picks("words", Msg.Click(Point { x: 0.0, y: 0.0 }))` sends where it was clicked, from 0.0 to 1.0.

## Desktop apps with their own window

`import "desktop"` opens a real window, with menus, shortcuts and dialogs of the system. The pages come from `import "ui"`. This is a whole app:

```fire
import "ui"
import "desktop"

struct State { text: str, path: str? }
enum Msg { Open, Save, Write(str) }

fn update(state: State, msg: Msg) -> State needs { Desktop, Fs } {
    match msg {
        .Open => match Desktop.open_file("Open a text", ["txt"]) {
            some(path) => State { path: some(path), text: Fs.read_text(path) ?? "" }
            none => state                           // the person changed their mind
        }
        .Save => {
            let path = state.path ?? Desktop.save_file("Save the text", "new.txt", ["txt"]) ?? ""
            if path == "" { return state }
            if !Fs.write_text(path, state.text) { Desktop.tell("Not saved", "${path} can't be written.") }
            State { ..state, path: some(path) }
        }
        .Write(text) => State { ..state, text: text }
    }
}

fn view(state: State) -> Page {
    page(state.path ?? "New text", theme(.Night), [      // also the title of the window
        workspace([stack([nav_button(.Folder, "Open", Msg.Open, false), nav_button(.Save, "Save", Msg.Save, false)])],
            [long_field("Text", "text").value(state.text).sends(Msg.Write(""))])
    ])
}

fn start() needs { Desktop, Fs, Random } {
    let look = window("Texts", 900, 640).with_dark_frame()
        .with_menu("File", [command("Open...", "Ctrl+O", Msg.Open), command("Save", "Ctrl+S", Msg.Save), menu_line(), quit_command("Quit")])
    match run_app(look, app(State { text: "", path: none }, (s, m) => update(s, m), view)) {
        .Ok(_) => {}                                // the window was closed
        .Err(why) => print(why)
    }
}

test "opens a text" {
    provide { MemFs, FakeDesktop(["a.txt"]) } {
        Fs.write_text("a.txt", "hello")
        assert update(State { text: "", path: none }, .Open).text == "hello"
    }
}
```

- An `update` that needs services goes into `app` as `(s, m) => update(s, m)`.
- **The window:** `window(title, width, height)`, then `.with_least_size(400, 300)` `.with_fixed_size()` `.with_dark_frame()` `.with_menu(name, commands)` `.with_tray(commands)` (an icon next to the clock; closing then only hides the window, so put `quit_command("Quit")` into it) `.with_close(Msg.Close)` (the app gets this message in place of being closed, and calls `Desktop.close()` itself). It opens with the size it had last time.
- **Commands:** `command(words, "Ctrl+Shift+S", Msg.SaveAs)` gives the app a message, like a button. `""` means no shortcut. Also `menu_line()` `quit_command(words)` `fullscreen_command(words)`.
- **`Desktop`:** `open_file(title, kinds) -> str?` `open_files(title, kinds) -> [str]` `open_folder(title) -> str?` `save_file(title, name, kinds) -> str?` `ask(title, text) -> bool` `tell(title, text)` `notify(title, text)` `copy(text)` `paste() -> str?` `minimize()` `maximize()` `fullscreen()` `close()` `open_outside(address) -> bool` (a website or file, in its usual program). `kinds` are the ends of file names, like `["png", "jpg"]`, or `[]` for all.
- **The icon** is a picture with the name of the program next to it: `notes.png` for `notes.fire`, 256 by 256 points. `fire build notes.fire` makes one file with everything in it.
- Links to other websites open in the browser. A program has one window.
- Windows draws the page with WebView2, which is part of Windows 11 and comes to Windows 10 with updates. Linux needs WebKitGTK (`sudo apt install libwebkit2gtk-4.1-0`). Without it, `run_app` gives an error that says so.

## Web: servers and APIs

`Request { method: str, url: str, headers: [str: str], body: str }` and `Response { status: int, headers: [str: str], body: str }` are built in. `Http.get` gives the text of a page, and an error for a status of 400 or more. `Http.send` gives every answer as a `Response`.

A web server is a function from a request to a response:

```fire
struct Sum { a: int, b: int }

fn handle(request: Request) -> Response {
    match "${request.method} ${request.path()}" {
        "GET /" => html_reply(200, "<h1>Hello ${html_escape(request.query().get("name") ?? "you")}</h1>")
        "POST /add" => {
            let sum: Result<Sum, str> = from_json(request.body)
            match sum {
                .Ok(s) => json_reply(200, s.a + s.b)
                .Err(why) => text_reply(400, why)
            }
        }
        _ => text_reply(404, "not found")
    }
}

fn start() needs { Server } {
    match Server.listen("localhost:8080", handle) { // runs until it is stopped
        .Ok(_) => {}
        .Err(why) => print(why)
    }
}

test "adds" {
    let request = Request { method: "POST", url: "/add", headers: [:], body: "{\"a\": 1, \"b\": 2}" }
    assert handle(request).body == "3"
}
```

Call `start()` from `fn main() needs { Server }`. `handle` can need services too, and its layers keep their variables between requests. Also there: `page_reply(200, page)` from `import "ui"`, `folder_reply("photos", "cat.jpg")` (also from there) for files in a folder, `file_reply("image/png", to_png(picture))` for any file from `bytes`, `form_values(request.body)` for forms, `url_encode(text)` and `url_decode(text)`. Use `html_escape` for every text that a visitor can change.

## AI models in your program

```fire
fn summarize(text: str) -> Result<str, str> needs { Ai } {
    Ai.ask("Summarize this in one sentence:\n${text}")
}

fn show() needs { Http, Env } {
    provide { Claude("claude-opus-5-6") } {
        match summarize("Fire is a small language.") {
            .Ok(answer) => print(answer)
            .Err(why) => print("no answer: ${why}")
        }
    }
}

test "summarizes" {
    provide { FakeAi(["Short."]) } { assert summarize("...") == .Ok("Short.") }
}
```

`Claude(model)` reads the API key from the environment variable `ANTHROPIC_API_KEY`; never write a key in a program. For a conversation use `Ai.chat([.System("Be brief."), .User("Hi"), .Assistant("Hello!"), .User("Bye")])`.

Every other model with an address in the style of OpenAI works with `ChatAi(address, model, key_name)`, where `key_name` is the environment variable with the key, or `""` when there is none:

- on this computer with Ollama: `ChatAi("http://localhost:11434/v1", "qwen3.5:4b", "")`
- OpenAI: `ChatAi("https://api.openai.com/v1", "the-model", "OPENAI_API_KEY")`
- Gemini: `ChatAi("https://generativelanguage.googleapis.com/v1beta/openai", "the-model", "GEMINI_API_KEY")`

For anything else write your own layer: `layer Other(url: str): Ai needs { Http, Env } { ... }` with `ask` and `chat`.

## Security

`import "crypto"` has well-known methods, so never write your own for real use. Everything works on `bytes`.

```fire
import "crypto"

fn main() needs { Random } {
    print(sha256("hello".to_bytes()).hex())        // a fingerprint; also sha512, hmac_sha256(key, data)

    let stored = hash_password("open sesame")      // store this, never the password
    print(check_password("open sesame", stored))   // true

    let key = new_key()
    let secret = encrypt("meet at 9".to_bytes(), key)
    match decrypt(secret, key) {                   // none if the key is wrong or something was changed
        some(data) => print(data.to_str() ?? "")
        none => print("can't be opened")
    }

    let signature = sign("I agree".to_bytes(), key)
    print(is_signed("I agree".to_bytes(), signature, public_key(key)))
}
```

Also there: `lock(data, password)` and `unlock(data, password) -> bytes?` encrypt with a password, `new_token()` makes a text nobody can guess, `random_bytes(n)`, `same(a, b)` compares secrets safely, and `key_from_password(password, salt)`. Only check computers and connections that are yours or that you were asked to check.

## Learning: models that train on this computer

`import "learn"` trains models on this computer, on its processor. For numbers in, numbers out, a `Network` is enough:

```fire
import "learn"

fn main() needs { Random } {
    let inputs = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [1.0, 1.0]]
    let answers = [[0.0], [1.0], [1.0], [0.0]]
    // 2 numbers go in, 8 in the middle, 1 comes out. Then 500 steps, each going 0.05 far.
    let net = network([2, 8, 1]).train(inputs, answers, 500, 0.05)
    for out in net.predict(inputs) { print(out[0].round()) }
}
```

For your own models, weights are a map of tables, and a function works out the loss: how wrong the model is.

```fire
import "learn"

fn main() {
    provide { SeededRandom(1), Recorder } {
        let points = random_table(20, 3, 1.0)
        // The right answer is the column with the largest number.
        let right = range(0, 20).map(i => {
            let row = points.row_of(i)
            if row[0] > row[1] && row[0] > row[2] { 0 } else if row[1] > row[2] { 1 } else { 2 }
        })
        let mut l = learner(["w": random_table(3, 3, 0.1), "b": zeros(1, 3)], 0.1)
        for i in 0..100 {
            l = l.learn(w => given(points).matmul(w["w"]).plus(w["b"]).surprise(right))
        }
        print(l.loss < 0.2)
    }
}
```

- Tables: `Tensor { rows: int, cols: int, data: floats }` `table([[1.0]])` `zeros(rows, cols)` `random_table(rows, cols, size)` `t.row_of(i) -> [float]` `product(a, b)` `dot(a, b)`.
- In a loss (needs `Tape`, from the layer `Recorder`): `given(tensor)` `plus` `minus` `times` (each with a table of the same size or a single row) `scaled(x)` `matmul` `relu()` `tanh()` `sigmoid()` `silu()` `normalize()` `pick_rows([int])` `reshape(rows, cols)` `asks.attention(offers, gives, length, heads)`, and at the end `mean_square(tensor)` or `surprise([int])`, where the answer -1 doesn't count. `Tape.value(v)` is the table of a step.
- Learning: `learner(weights, rate)` `l.learn(loss)`, or `gradients(weights, loss)` on several cores with `parallel_map`, then `l.improve(average(parts))`. Choosing: `chances(scores, heat)` `choose(chances)`.
- `to_json(l.weights)` saves a model. `examples/names.fire` is a whole small language model.

## Bits, bytes and many numbers

```fire
// A checksum: every byte changes all the bits of the result.
fn checksum(data: bytes) -> int {
    let mut hash = 0xcbf29ce484222325
    for b in data { hash = (hash ^ b).wrap_mul(0x100000001b3) }
    hash
}

fn main() {
    print(6 & 3 | 1 << 4)             // 18. Also ^ ~ >> and >>> (fills with zeros), and &= |= ^= <<= >>= >>>=
    print(checksum("fire".to_bytes()).hex())

    let mut data = new_bytes(2)       // two zeros
    data[0] = 0xff                    // a byte is an `int` from 0 to 255
    data += "hi".to_bytes()
    print(data.hex())                 // ff006869
    for i, b in data { print("${i}: ${b}") }

    let mut xs = new_floats(1000)     // 1000 zeros. `floats` works like [float], and "learn" uses it
    for i in 0..xs.len() { xs[i] = i.to_float().sqrt() }
    print(xs[9])
}
```

`+`, `-` and `*` stop the program when a number gets too large; the `wrap_` methods go around instead. Shifts bind tighter than `&`, then `^`, then `|`, and all of them tighter than comparisons.

## Cores: use all of the processor

`xs.parallel_map(f)` gives the same list as `xs.map(f)`, but shares the work between all processor cores. Text that `f` prints comes in order, and the first item that fails stops the program. Use it when each item takes a while, such as the rows of a picture.

```fire
fn primes_below(n: int) -> int { range(2, n).filter(x => range(2, x).all(d => d * d > x || x % d != 0)).len() }

fn main() { print([100, 200, 300].parallel_map(primes_below)) }
```

`f` can't use services from outside, because the other cores don't have them. Read files or draw random numbers before, and only work things out in `f`. It can provide its own layers: `x => provide { SeededRandom(x) } { ... }`.

## Tests, files and apps

`test "name" { assert a == b }` shows both sides when it fails. `test "name" (n: int, xs: [str]) { ... }` runs 100 times with made-up values.

`import "lib/stats.fire"` adds everything from another file. There is no prefix, and names must differ. `private fn` stays in its own file.

`fire build name.fire` makes `name.exe`, or `name` on Linux, which runs on computers without Fire. The licenses of Fire and of the packages inside come along: `name.exe --fire-licenses` shows them, as `fire licenses` does. An app with a window has no console, so write `name.exe --fire-licenses > licenses.txt`.

A name that starts with a capital letter is a type, service or layer. Everything else is lower case.
