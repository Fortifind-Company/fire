# Fire

A small, typed programming language. Its main ideas come from [Blood](https://github.com/anomalyco/blood): functions say which services they use, and tests can replace them.

```
fn page_size() -> int needs { Fs } {
    let text = Fs.read_text("page_size.txt") ?? ""
    parse_int(text) ?? 25
}

test "reads the size from a file" {
    provide { MemFs } {
        Fs.write_text("page_size.txt", "50\n")
        assert page_size() == 50
    }
}
```

Calling `page_size()` where no `Fs` is available is an error before the program runs.

## Use it

```
cargo build --release
target/release/fire                               # REPL
target/release/fire run examples/hello.fire
target/release/fire test examples/services.fire
target/release/fire check examples/shapes.fire
```

## The language

| | |
|---|---|
| Types | `int` `float` `bool` `str` `()`, lists `[int]`, maps `[str: int]`, optional values `int?` |
| Variables | `let x = 1`, `let mut n: int = 0`, then `n += 1` |
| Functions | `fn add(a: int, b: int) -> int { a + b }` (the last expression is the result). `x.f(y)` also calls `f(x, y)` |
| Function values | `x => x * 2`, `(a: int, b: int) => a + b`, or a function's name. Their type is written `fn(int) -> int` |
| Maps | `["a": 1]`, empty `[:]`, `m["a"] = 2`. `m["b"]` stops the program if the key is missing; `m.get("b")` gives `none` |
| Text | `"total: ${a + b}"` |
| Structs | `struct User { id: int, name: str }`, `User { id: 1, name: "Ada" }`, `u.name` |
| Enums | `enum Shape { Circle(float), Empty }`, `Shape.Circle(2.0)`, or `.Circle(2.0)` when the type is known |
| Generics | `struct Stack<T> { items: [T] }`, `fn last<T>(xs: [T]) -> T? { ... }`. `<T: Ord>` allows `<` and sorting, `<T: Num>` allows arithmetic too |
| Branches | `if a { 1 } else { 2 }`, `match s { .Circle(r) => r, .Empty => 0.0 }` |
| Loops | `while c { }`, `for i in 0..10 { }`, `for x in xs { }`, `for i, x in xs { }`, `for key, value in m { }`, `break`, `continue` |
| Optional values | `some(1)`, `none`, `value ?? default`, `value?` to return early with `none` |
| Errors | `Result<int, str>` is `.Ok(1)` or `.Err("why")`. `value?` returns early with the error |
| Services | `service`, `layer`, `needs { }`, `provide { } { }` |
| Tests | `test "name" { assert a == b }` |
| Property tests | `test "name" (n: int, xs: [str]) { ... }` runs 100 times with made-up values, then shrinks a failure to the simplest one |
| Imports | `import "lib/stats.fire"`, relative to the file that says it. `private fn` (or `struct` and so on) stays in its own file |

Types inside a function are worked out for you. Function values keep copies of the variables they use, and the services that were available where they were made.

An import adds everything the other file declares, except its `main` and tests. Names that aren't `private` are shared by all files, so they must differ. Maps keep their keys sorted.

Lists, maps and structs are copied when assigned, so changing one never changes another. `match` must cover every case. Whole numbers that get too large stop the program instead of wrapping.

**Functions:** `print` `str` `panic` `parse_int` `parse_float`

**Methods**
- `str`: `len` `trim` `upper` `lower` `contains` `starts_with` `ends_with` `split` `lines` `replace` `chars` `slice` `find` `repeat`
- lists: `len` `push` `pop` `contains` `join` `reverse` `sort` `slice` `min` `max` `map` `filter` `fold` `any` `all` `find` `sort_by`
- maps: `len` `has` `get` `remove` `keys` `values`
- `int`: `to_float` `abs`
- `float`: `to_int` `sqrt` `floor` `round` `abs`
- optional values: `is_some` `is_none` `map`

**Services** (`main` gets the real ones; tests use layers)

| Service | Functions | Layer for tests |
|---|---|---|
| `Console` | `write(text)`, `read_line() -> str?` | `ScriptedConsole(lines)` |
| `Fs` | `read_text(path) -> str?`, `write_text(path, text) -> bool` | `MemFs` |
| `Clock` | `now_ms() -> int` | `FixedClock(at)` |
| `Env` | `args() -> [str]`, `get(name) -> str?` | `FixedEnv(args, vars)` |
| `Random` | `int(low, high) -> int`, both ends included | `SeededRandom(seed)` |

`print` always works and is not a service.

## Not there yet

Your own limits on type parameters, namespaces for imports, tasks that run at the same time, programs as separate `.exe` files, WebAssembly and ownership checking.

## How it works

`lexer.rs` → `parser.rs` → `check.rs` (types and services, with `exhaustive.rs` for `match`) → `jit.rs` (machine code, made in memory each time a program starts, with [Cranelift](https://cranelift.dev)) → `runtime.rs` (what that code calls for text, maps, services and errors), with the containers for structs and maps in `values.rs`. The built-in services and layers are declared in `prelude.fire`.

`cargo test` runs everything.

On Windows, linking fails if this folder's full path is very long. Point the build somewhere shorter first: `$env:CARGO_TARGET_DIR = "C:\fire-build"`.

## Speed

`bench/` runs the same work in Fire and Node. Milliseconds on one Windows PC, the middle of 7 runs:

| | Fire | Node | Node without its JIT |
|---|---|---|---|
| Function calls (`fib(30)`) | 13 | 18 | 124 |
| List updates (sieve) | 60 | 46 | 170 |
| Lists with `map`, `filter`, `fold` | 6 | 26 | 55 |
| Text and maps | 26 | 21 | 34 |
| Structs | 26 | 14 | 135 |
| Float arithmetic | 24 | 35 | 654 |

Ints, floats and bools live in registers. List functions like `map` become plain loops when the function is written in place or given by name. Maps are hash tables that work out their sorted order when a program goes over them, so repeated passes over a very large map are slower than looking things up in it.
