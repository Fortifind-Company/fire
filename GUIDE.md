# Fire for AI models

Fire is a small, typed language. You have not seen it before: it looks like Rust, but the rules below are different. Use only what is written here. If it isn't here, Fire doesn't have it.

## Working loop

1. Write the program in `name.fire`.
2. `fire check name.fire` finds mistakes without running it. Errors show the place and usually say what to write.
3. `fire test name.fire` runs its tests, `fire run name.fire` runs `main`.

## A whole program

```fire
// Comments start with two slashes.
struct Item {
    name: str
    price: float
    tags: [str]
}

enum Size { Small, Large(int) }

fn total(items: [Item]) -> float {
    items.fold(0.0, (sum, item) => sum + item.price)
}

fn describe(size: Size) -> str {
    match size {
        .Small => "small"
        .Large(n) => "large, ${n}"
    }
}

fn main() {
    let items = [Item { name: "tea", price: 2.5, tags: ["hot"] }, Item { name: "cake", price: 4.0, tags: [] }]
    print("total: ${total(items)}")
    print(describe(Size.Large(3)))
    for i, item in items { print("${i}: ${item.name}") }
}

test "adds prices" {
    assert total([]) == 0.0
}
```

## Rules that differ from Rust, Python and JavaScript

- Only functions, types, services, layers, tests and imports go at the top level. No global variables, no nested `fn`.
- The last expression of a block is its value. `return x` leaves early. Lines end by themselves; `;` is optional.
- `let x = 1` can't change. `let mut x = 1` can. Parameters can't change; copy one with `let mut y = x`.
- Everything is copied when assigned or passed. There are no references, no `&`, no `clone`. Changing a copy never changes the original, so a function that changes something must return it: `list = add(list, x)`.
- `int` and `float` never mix: `n.to_float() * 1.5`, `x.to_int()`. `7 / 2` is `3`. Numbers too large for 64 bits stop the program.
- Text uses double quotes. `"${a + b}"` puts values in text, with any expression inside. `+` joins text with text only. Use `str(x)` for other values. `print` takes exactly one value.
- `if` and `match` give values: `let a = if x > 0 { 1 } else { 2 }`. Conditions must be `bool`. Use `&&`, `||` and `!`.
- There is no `if let`, no conditions or `|` in `match` arms, no `loop`, no `impl`, no `class`, no tuples, no `as`, no `++`, no exceptions, no `null`, no default parameters.
- Methods are functions: `x.area()` calls `fn area(x: Shape) -> float`.
- Function values are `x => x * 2`, `(a, b) => a + b`, or `x => { ... }`. They keep copies of the variables they use and can't change them. Use a `for` loop to change a variable. In `let f = (x: int) => x + 1` the types must be written.

## Types

`int` `float` `bool` `str` `()`, `[int]` (list), `[str: int]` (map), `int?` (may be missing), `fn(int, str) -> bool`, `Result<int, str>`, and your own.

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

## Lists and maps

```fire
fn main() {
    let mut xs: [int] = []        // an empty list needs its type
    xs.push(3)
    xs += [1, 2]
    xs[0] = 5
    print(xs.sort())              // [1, 2, 5]: a new list, `xs` stays as it was
    let last = xs.pop()           // some(2)
    print(last ?? 0)

    let mut ages: [str: int] = [:] // an empty map
    ages["Ada"] = 36
    ages["Ada"] += 1               // stops the program if the key is missing
    ages["Bo"] = (ages.get("Bo") ?? 0) + 1
    for name, age in ages { print("${name} is ${age}") } // sorted by key

    for i in 0..3 { print(i) }     // 0 1 2, and `0..=3` includes 3
    let mut n = 10
    while n > 0 { n -= 3 }
}
```

`xs[i]` and `map[key]` stop the program when there is nothing there. Check `xs.len()`, or use `map.get(key)`, which gives an optional value. Indexes can't be negative. Ranges only work in `for`.

## All methods

- `str`: `len()` `trim()` `upper()` `lower()` `contains(s)` `starts_with(s)` `ends_with(s)` `split(s)` `lines()` `replace(from, to)` `chars() -> [str]` `slice(from, to)` `find(s) -> int?` `repeat(n)`
- list: `len()` `push(x)` `pop() -> T?` `contains(x)` `reverse()` `sort()` `sort_by(x => key)` `slice(from, to)` `min() -> T?` `max() -> T?` `map(f)` `filter(f)` `fold(start, (total, x) => ...)` `any(f)` `all(f)` `find(f) -> T?`, and `join(s)` for lists of text
- map: `len()` `has(key)` `get(key) -> V?` `remove(key) -> V?` `keys()` `values()`
- `int`: `to_float()` `abs()`. `float`: `to_int()` `sqrt()` `floor()` `round()` `abs()` (the last three give a `float`)
- optional: `is_some()` `is_none()` `map(f)`

Only `push`, `pop` and `remove` change something. `reverse` and `sort` give a new list. `slice(from, to)` leaves out `to`, and both must be inside the text or list. A character is a `str` of length 1.

Functions: `print(x)` `str(x)` `panic(text)` `parse_int(text) -> int?` `parse_float(text) -> float?`

## Missing values and errors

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

`?` works on optional values in functions that return an optional value, and on a `Result` in functions that return a `Result` with the same error type.

## Services: how to reach files, time and the terminal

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
| `Fs` | `read_text(path) -> str?` `write_text(path, text) -> bool` | `MemFs` |
| `Clock` | `now_ms() -> int` | `FixedClock(at)` |
| `Env` | `args() -> [str]` `get(name) -> str?` | `FixedEnv(args, vars)` |
| `Random` | `int(low, high) -> int`, both ends included | `SeededRandom(seed)` |

`print` needs no service. A layer that uses other services says so: `layer FileLog: Log needs { Fs } { ... }`.

## Tests and files

`test "name" { assert a == b }` shows both sides when it fails. `test "name" (n: int, xs: [str]) { ... }` runs 100 times with made-up values.

`import "lib/stats.fire"` adds everything from another file. There is no prefix, and names must differ. `private fn` stays in its own file.

A name that starts with a capital letter is a type, service or layer. Everything else is lower case.
