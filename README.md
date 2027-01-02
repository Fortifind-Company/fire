<p align="center">
  <img src="assets/banner.svg" width="100%" alt="K++, a small, typed programming language that runs as machine code">
</p>

<p align="center">
  <a href="https://kpplang.vercel.app/"><b>Website</b></a> &nbsp;·&nbsp;
  <a href="https://kpplang.vercel.app/docs/"><b>Docs</b></a> &nbsp;·&nbsp;
  <a href="#start"><b>Start</b></a> &nbsp;·&nbsp;
  <a href="#what-you-can-make"><b>What you can make</b></a> &nbsp;·&nbsp;
  <a href="#libraries"><b>Libraries</b></a> &nbsp;·&nbsp;
  <a href="#speed"><b>Speed</b></a> &nbsp;·&nbsp;
  <a href="#for-ai-models"><b>For AI models</b></a> &nbsp;·&nbsp;
  <a href="#the-language"><b>The language</b></a> &nbsp;·&nbsp;
  <a href="GUIDE.md"><b>Guide</b></a>
</p>

K++ is one program for Windows and Linux. With it you can write websites, desktop apps, databases, security tools and models that learn, without installing anything else.

What sets it apart from most languages: **a function says which services it uses, and a test can replace them.**

```rust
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

`Fs` is the files of the computer, and `MemFs` only pretends to be. Calling `page_size()` where no `Fs` is available is an error before the program runs. This idea comes from [Blood](https://github.com/anomalyco/blood).

<table>
  <tr>
    <td width="50%"><img src="assets/cafe.png" alt="A dark website with stars and the words: Coffee for people who are still awake"></td>
    <td width="50%"><img src="assets/shop.png" alt="A light page with a search field, three items to sell and a table of sales"></td>
  </tr>
  <tr>
    <td align="center"><a href="examples/cafe.kpp">cafe.kpp</a>, a website in about 80 lines, without HTML, CSS or JavaScript</td>
    <td align="center"><a href="examples/shop.kpp">shop.kpp</a>, an app that keeps its data in a database</td>
  </tr>
</table>

## Start

1. On Windows, get `kpp.exe` from the [latest release](https://github.com/Fortifind-Company/kpp/releases/latest), and put it into a folder `bin` inside this project. On Linux, unpack `kpp-linux-x64.tar.gz` from there and put `kpp` into `bin`.
2. Try an example. On Linux, write `bin/kpp` in place of `bin\kpp`:

```
bin\kpp run examples/hello.kpp
```

| Command | What it does |
|---|---|
| `bin\kpp` | Type K++ code and see what it does |
| `bin\kpp run examples/hello.kpp` | Runs a program |
| `bin\kpp check examples/shapes.kpp` | Finds all mistakes and says what to write instead |
| `bin\kpp test examples/services.kpp` | Runs the tests in a file |
| `bin\kpp new dashboard` | Starts with a template: `landing`, `dashboard`, `settings` or `editor` |
| `bin\kpp build examples/words.kpp` | Makes `words.exe`, or `words` on Linux, which runs on such computers without K++ |
| `bin\kpp guide` | The language on two pages. `guide web` or `guide sort_by` tells more |
| `bin\kpp mcp` | Says how to connect AI apps |
| `bin\kpp setup` | Shows `.kpp` files with the K++ icon in Windows |
| `bin\kpp licenses` | The licenses of K++ and of the packages inside |

<details>
<summary><b>Make K++ yourself</b></summary>

<br>

**Linux:** run `./build.sh`. The result works on systems at least as new as yours. `./build.sh --portable` makes one for nearly every Linux since 2018 (glibc 2.28), and says what it needs. Only computers with processors by Intel and AMD have been tried.

**Windows:** run `build.ps1` once, which also makes the extension for VS Code. It needs [Rust](https://rustup.rs) with the Visual C++ build tools, and takes a few minutes the first time.

On Windows, linking fails if this folder's full path is very long. Point the build somewhere shorter first: `$env:CARGO_TARGET_DIR = "C:\kpp-build"`.

</details>

## What you can make

| | Try |
|---|---|
| **Animated websites** | `kpp run examples/cafe.kpp`, then open http://localhost:8080. Pages, themes and motion |
| **Desktop apps** | `kpp run examples/notes.kpp` opens a real window with menus, shortcuts and dialogs, and `kpp build examples/notes.kpp` makes one file of it, with its icon. See [Desktop apps](#desktop-apps) |
| **Apps with a database** | `kpp run examples/shop.kpp` keeps the stock and the sales of a shop |
| **APIs and handmade pages** | `kpp run examples/site.kpp`. `kpp run examples/weather.kpp` asks a website |
| **Models that learn** | `kpp run examples/names.kpp` trains a small language model in a few seconds, and it makes up names of its own. Everything in it, from attention to training, is written in K++ |
| **Chats with AI models** | `kpp run examples/chatbot.kpp` talks to Claude and needs your own API key in `ANTHROPIC_API_KEY`. `ChatAi` does the same with models of other companies, or on your own computer |
| **Security tools** | `kpp run examples/guard.kpp` notices changed files, reads logs for attacks, checks the open ports of this computer, and locks files with a password |
| **Reports from spreadsheets** | `kpp run examples/report.kpp` reads sales, groups them and adds up the months |
| **Automation** | `kpp run examples/tidy.kpp` sorts a messy folder, and can undo it |
| **Windows itself** | `kpp run examples/computer.kpp` asks for memory, disk and battery, and `kpp run examples/piano.kpp` plays a tune |
| **Linux itself** | `kpp run examples/linux.kpp` asks the library of C the same |
| **Libraries of Python** | `kpp run examples/python.kpp`, with Python installed |
| **Your own library in C or Rust** | [`examples/native`](examples/native) draws a fractal with one |
| **Low-level work** | `kpp run examples/sha256.kpp`: bits and bytes, as fast as the same code in JavaScript |
| **The website of K++** | [kpplang.vercel.app](https://kpplang.vercel.app/) is written in K++, and K++ calculates the flames. The code is in [`website`](website) |
| **All of it on one page** | [Campfire](Campfire/new%20test/main.kpp), a live website with a zoomable fractal, a race against JavaScript, the weather and saved messages. Double-click `Campfire/new test/start.cmd` |

`kpp build <file>` makes one program with everything in it, for the kind of system that it runs on. The text of the program is inside and can be read, so keep no secrets in it. The licenses of K++ and of the packages inside come along, and the program shows them with `--kpp-licenses`.

## Editors and Windows

`editors/vscode` is an extension for VS Code and the editors made from it, such as Cursor, Windsurf and Antigravity. It gives K++ code its colors, shows the mistakes that `kpp check` finds, and has a button that runs the program. In VS Code, search the extensions for `kpplang`, or get [K++ (kpplang)](https://marketplace.visualstudio.com/items?itemName=fortifind-company.kpp-language) from the store. `bin\kpp run tools/extension.kpp` packs it into `bin/kpp.vsix`, and **Extensions: Install from VSIX...** in the editor installs that file.

`bin\kpp setup` tells Windows what `.kpp` files are. They get the K++ icon, a double click opens them in your editor, and **Run with K++** is in the menu of the right mouse button. `bin\kpp setup remove` takes it back.

## Libraries

Fourteen libraries are part of K++. `kpp guide <name>` tells what each one has.

| Import | For |
|---|---|
| `"ui"` | pages and apps: blocks such as `hero`, `card`, `form` and `button`, ten themes, animations, and `app` for pages that change |
| `"desktop"` | windows, menus, shortcuts, file dialogs, an icon next to the clock |
| `"database"` | data in a file, found again with SQL. [SQLite](https://sqlite.org) is part of K++, and `kpp check` compares the SQL with the tables and structs of the program |
| `"learn"` | tables of numbers, gradients, attention and training on the processor |
| `"crypto"` | fingerprints, password storage, encryption and signatures, built on the RustCrypto and dalek projects |
| `"dates"` | days, times, the calendar, reading and writing dates |
| `"patterns"` | regular expressions, which never take forever |
| `"csv"` | tables from and for spreadsheets |
| `"math"` | statistics, primes, equations, areas |
| `"collections"` | sets, queues, groups, shortest ways |
| `"text"` | padding, wrapping, words, similar words, numbers with fixed places |
| `"terminal"` | command line options, colors, tables, questions |
| `"python"` | everything that is installed for Python, such as numpy and pandas |
| `"memory"` | reading and writing at addresses, for libraries in C |

### Desktop apps

<img src="assets/dashboard.png" width="100%" alt="A dark desktop app with a panel at the side, three numbers, a line chart and a table of orders">

`kpp new dashboard` writes this app, in about 130 lines without HTML, CSS or JavaScript. The window, its menus and its dialogs belong to the system, and the system's own web view draws the page: WebView2 on Windows, WebKitGTK on Linux.

| | K++ | Electron |
|---|---|---|
| Draws the page with | what the system has | a copy of Chromium in every app |
| An app is | one file of about 15 MB | a folder, usually more than 100 MB |
| Looks the same everywhere | nearly: two engines draw it | yes |
| Several windows, updates by itself, macOS | not yet | yes |

`kpp guide desktop` tells how it works.

### Libraries in other languages

K++ calls libraries that offer functions in the way of C: the ones of Windows and Linux, and your own `.dll` or `.so` files. C, C++ and Rust are tested; Go, Zig and C# can make such files too, but nobody has tried them with K++ yet. A service says what the library has, and that is all there is to do:

```
service Kernel from "kernel32" {
    fn GetTickCount64() -> u64
}

fn main() needs { Kernel } { print("On for ${Kernel.GetTickCount64() / 3600000} hours") }
```

`kpp check` looks into the library and finds wrong names, and if a library crashes, the error says in which function. `kpp guide native` tells more. An AI app that is connected to K++ can only use libraries after you allow it with `kpp mcp --allow C`.

`import "python"` runs the Python that is installed on the computer inside the program, with everything from `pip install`.

## Speed

`bench/` runs the same work in K++, Python 3.14 and Node 24. Milliseconds on one Windows PC, the middle of 9 runs in turns:

| | K++ | Python | Node |
|---|---|---|---|
| Function calls (`fib(30)`) | 3 | 182 | 17 |
| List updates (sieve) | 8 | 346 | 43 |
| Lists with `map`, `filter`, `fold` | 2 | 55 | 26 |
| Text and maps | 17 | 56 | 19 |
| Structs | 3 | 260 | 13 |
| Float arithmetic | 24 | 1723 | 34 |

These are small tests that measure one thing each, so a whole program can turn out differently. With floats, the processor itself is the limit.

And 16 kinds of work compared with Rust 1.99 (`bench/rust.kpp` and `bench/rust.rs`), the middle of 15 runs in turns. Rust is compiled with `-O`. Each program times its own work, so the time to translate it doesn't count for either:

| | K++ | Rust |
|---|---|---|
| Making and walking trees | 148 | 460 |
| Putting a long text together | 45 | 89 |
| Maps with ints as keys | 144 | 208 |
| Edit distance | 61 | 88 |
| Multiplying matrices | 72 | 93 |
| Calls that call themselves (`ack(3, 9)`) | 27 | 35 |
| Taking texts apart | 189 | 238 |
| Sorting | 73 | 74 |
| Hashing numbers | 119 | 119 |
| Fractal | 48 | 48 |
| Sorting by hand | 56 | 55 |
| Collatz | 59 | 57 |
| Planets | 51 | 49 |
| Lists of structs | 44 | 42 |
| Lists in lists | 50 | 47 |
| A small virtual machine | 120 | 94 |

The Rust programs are written in the usual way, with its standard library. Someone who spends time on them can make several of them faster, for example with another hash function or a store for the trees. K++ also stops when an int gets too large, which Rust doesn't check with `-O`.

Calls into the library of C (`bench/library.kpp`), in nanoseconds for each, the middle of 3 runs. Python uses `ctypes`, which comes with it; packages written in C for Python are faster than that. Node has nothing built in to compare with:

| | K++ | Python |
|---|---|---|
| Numbers (`abs`) | 4 | 515 |
| Texts (`strlen`) | 69 | 479 |
| Structs (`div`) | 145 | 833 |
| `qsort` that calls back, for one item | 2445 | 14830 |

<details>
<summary><b>Where the speed comes from</b></summary>

<br>

Ints, floats, bools and structs of up to 7 of them live in registers. Lists of them, also of such structs, keep the bare numbers next to each other. List functions like `map` become plain loops when the function is written in place or given by name, and several in a row, like `map`, `filter` and `fold`, share one loop when their functions only use numbers, and `range(0, n).map(...)` doesn't make a list of the numbers first. What the condition of a loop has just read or multiplied isn't worked out again in its body. A loop that uses a list only item by item looks up once where the list is. A function that calls itself and only calculates with numbers is made twice: a fast version that contains a few copies of itself, so fewer real calls are left, and an exact one that takes over when something goes wrong and finds out what. Checks are left out only where the code before them already makes sure, like `xs[i]` after `i >= 0 && i < xs.len()`. A loop like `for k in 0..n { s += a[i * n + k] }` is tested once before it starts: when its first and last round are fine, all of them are, and it runs without checks. Otherwise the usual version runs and finds the exact error. Too large numbers, wrong indexes and too much recursion still stop the program with the same error. On Windows, very large lists grow in place instead of being copied. Maps are hash tables that work out their sorted order when a program goes over them, so repeated passes over a very large map are slower than looking things up in it. With ints as keys, the program looks in the table itself, without a call. And since some processors run a small loop up to twice as slowly when its jumps lie badly in memory, every function starts where its loops run well.

</details>

## For AI models

K++ is new, so AI models have not seen it before. It is made so that they can write it anyway.

- **A guide that fits.** [GUIDE.md](GUIDE.md) is written for them: the first two pages are enough for most programs, and the rest is there to look up.
- **Errors that teach.** When code has a habit from Python, JavaScript, Rust, Go or Java in it, the error says what to write instead, and `kpp check` shows all mistakes at once.
- **A direct connection.** `kpp mcp` lets apps such as Claude, Codex, Gemini CLI and Cursor check, run and test K++ code. Programs from the AI can't use your files or the web unless you allow it.
- **Every other model.** The [SDKs for Python and JavaScript](sdk/README.md) also work with small models that can't use tools.

## The language

| | |
|---|---|
| Types | `int` `float` `bool` `str` `bytes` `floats` `()`, lists `[int]`, maps `[str: int]`, optional values `int?` |
| Variables | `let x = 1`, `let mut n: int = 0`, then `n += 1` |
| Functions | `fn add(a: int, b: int) -> int { a + b }` (the last expression is the result). `x.f(y)` also calls `f(x, y)` |
| Bits | `&` `\|` `^` `~` `<<` `>>` `>>>`, `0xff`, `0b101`, and `wrap_add`, `wrap_sub`, `wrap_mul` for numbers that go around |
| All cores | `xs.parallel_map(f)` gives the same as `xs.map(f)`, sooner |
| Function values | `x => x * 2`, `(a: int, b: int) => a + b`, or a function's name. Their type is written `fn(int) -> int` |
| Maps | `["a": 1]`, empty `[:]`, `m["a"] = 2`. `m["b"]` stops the program if the key is missing; `m.get("b")` gives `none` |
| Text | `"total: ${a + b}"` |
| Structs | `struct User { id: int, name: str }`, `User { id: 1, name: "Ada" }`, `u.name`, and `User { ..u, id: 2 }` for a changed copy |
| Enums | `enum Shape { Circle(float), Empty }`, `Shape.Circle(2.0)`, or `.Circle(2.0)` when the type is known |
| Generics | `struct Stack<T> { items: [T] }`, `fn last<T>(xs: [T]) -> T? { ... }`. `<T: Ord>` allows `<` and sorting, `<T: Num>` allows arithmetic too, `<T: Json>` allows `from_json` |
| Branches | `if a { 1 } else { 2 }`, `match s { .Circle(r) => r, .Empty => 0.0 }` |
| Loops | `while c { }`, `for i in 0..10 { }`, `for x in xs { }`, `for i, x in xs { }`, `for key, value in m { }`, `break`, `continue` |
| Optional values | `some(1)`, `none`, `value ?? default` (before comparisons: `x ?? 0 == 2` is `(x ?? 0) == 2`), `value?` to return early with `none` |
| Errors | `Result<int, str>` is `.Ok(1)` or `.Err("why")`. `value?` returns early with the error |
| Services | `service`, `layer`, `needs { }`, `provide { } { }` |
| Tests | `test "name" { assert a == b }` |
| Property tests | `test "name" (n: int, xs: [str]) { ... }` runs 100 times with made-up values, then shrinks a failure to the simplest one |
| Imports | `import "lib/stats.kpp"`, relative to the file that says it. `private fn` (or `struct` and so on) stays in its own file |

Types inside a function are worked out for you. Function values keep copies of the variables they use, and the services that were available where they were made.

An import adds everything the other file declares, except its `main` and tests. Names that aren't `private` are shared by all files, so they must differ. Maps keep their keys sorted.

Lists, maps and structs are copied when assigned, so changing one never changes another. `match` must cover every case. Whole numbers that get too large stop the program instead of wrapping.

<details>
<summary><b>Built-in functions and methods</b></summary>

<br>

**Functions:** `print` `str` `panic` `parse_int` `parse_float` `to_json` `from_json`, and for the web `text_reply` `html_reply` `json_reply` `html_escape` `path` `query` `form_values` `url_encode` `url_decode` `file_reply` `to_png`. Also `range` `new_bytes` `new_floats` `all_files`

- `str`: `len` `trim` `upper` `lower` `contains` `starts_with` `ends_with` `split` `lines` `replace` `chars` `slice` `find` `repeat` `to_bytes` `from_hex` `from_base64`
- lists: `len` `push` `pop` `contains` `join` `reverse` `sort` `slice` `min` `max` `map` `parallel_map` `filter` `fold` `any` `all` `find` `sort_by` `to_bytes` `to_floats`
- `bytes`: `len` `push` `slice` `find` `to_str` `hex` `base64` `to_list`
- `floats`: `len` `push` `slice` `to_list`
- maps: `len` `has` `get` `remove` `keys` `values`
- `int`: `to_float` `abs` `hex` `count_ones` `wrap_add` `wrap_sub` `wrap_mul`
- `float`: `to_int` `sqrt` `pow` `exp` `ln` `sin` `cos` `tan` `asin` `acos` `atan` `atan2` `tanh` `floor` `ceil` `round` `abs`
- optional values: `is_some` `is_none` `map`

</details>

<details>
<summary><b>Services</b></summary>

<br>

`main` gets the real ones, and tests use layers.

| Service | Functions | Layer for tests |
|---|---|---|
| `Console` | `write(text)`, `read_line() -> str?` | `ScriptedConsole(lines)` |
| `Fs` | `read_text` `write_text` `append_text` `read_bytes` `write_bytes` `list` `info` `make_folder` `move` `copy` `remove` | `MemFs` |
| `Process` | `run(program, args) -> Result<Output, str>`, `run_in(folder, program, args, input)` | `FakeProcess(answers)` |
| `Net` | `connect(host, port, timeout_ms)`, `send`, `receive`, `close`, `lookup(name)` | `FakeNet(answers)` |
| `Clock` | `now_ms() -> int`, `sleep_ms(ms)` | `FixedClock(at)` |
| `Env` | `args() -> [str]`, `get(name) -> str?` | `FixedEnv(args, vars)` |
| `Random` | `int(low, high) -> int`, both ends included | `SeededRandom(seed)` |
| `Http` | `get(url) -> Result<str, str>`, `send(request) -> Result<Response, str>` | `FakeHttp(pages)` |
| `Server` | `listen(address, handle) -> Result<(), str>` | call `handle` yourself |
| `Window` | `show(width, height, handle) -> Result<(), str>`, drawn by Edge or Chrome | call `handle` yourself |
| `Ai` | `ask(question) -> Result<str, str>`, `chat(messages) -> Result<str, str>` | `FakeAi(answers)` |
| `Db` from `import "database"` | `run(sql) -> Result<Changes, str>`, and the functions `find`, `insert`, `update`, `transaction` | `MemDb` |

`print` always works and is not a service. `Db` comes from the layer `Database("shop.db")`. `Ai` comes from a layer: `Claude("claude-opus-5-6")`, `ChatAi(address, model, key_name)` for models of other companies or on your own computer, or one of your own.

Your program answers one web request at a time, so `handle` never has to think about two at once. The server has no HTTPS of its own: on the internet, put it behind something that has.

</details>

## Not there yet

- **Packages:** there is no store of ready-made libraries like npm or PyPI, only the fourteen libraries that come with K++, your own files, and libraries of other languages.
- **Editors:** VS Code shows colors and mistakes, but doesn't complete names while you type, and there is no debugger.
- **Models:** they train on the processor. Large ones need graphics cards, which K++ can't use.
- **Waiting for several things at once:** `parallel_map` shares calculations, but services such as `Http` do one thing at a time. Answers from AI models come in one piece.
- **Other places:** Windows and Linux work, on processors by Intel and AMD. Macs and ARM processors haven't been tried. Pages are made on the server, not in the browser, because there is no WebAssembly yet. Phones can open the websites, but there are no phone apps.
- **The language:** no limits of your own on type parameters, no namespaces for imports, no ownership checking.

## How it works

`lexer.rs` → `parser.rs` → `check.rs` (types and services, with `exhaustive.rs` for `match`) → `jit.rs` (machine code, made in memory each time a program starts, with [Cranelift](https://cranelift.dev); `moves.rs` finds the last use of each variable, so that its value moves on instead of being copied, `known.rs` and `state.rs` work out which numbers an int can be, so that checks that can't fail are left out, `ahead.rs` finds what can be tested once before a loop, and `start.rs` chooses where in memory a function starts) → `runtime.rs` (what that code calls for text, maps, services and errors), with the containers for structs and maps in `values.rs`, lists of small structs in `rows.rs`, texts in `text.rs` and the allocator in `memory.rs`. Small functions that only use numbers become part of the code that calls them. `parallel.rs` gives every processor core the whole program for itself, so nothing is shared while they work. The built-in services and layers are declared in `prelude.kpp`. JSON is in `json.rs`, bytes in `bytes.rs`, files, programs and connections in `system.rs`, the library `crypto` in `crypto.kpp` and `crypto.rs`, the library `learn` in `learn.kpp` and `matrix.rs`, the library `database` in `lib/database.kpp` and `database.rs`, the libraries for everyday work in `lib/`, libraries in other languages in `check/library.rs` (their declarations), `dll.rs` (finding and loading, with `elf.rs` for what is inside the files of Linux), `foreign.rs` (calls there and back) and `crash.rs`, the web client and server in `web.rs`, app windows in `window.rs`, pages and apps in `ui/` (most of it is K++), real windows in `desktop/`, apps made by `kpp build` in `files.rs`, what Windows knows about `.kpp` files in `setup.rs`, the icon in `build.rs`, the connection for AI apps in `mcp.rs`, and the guide by topic in `guide.rs`.

`cargo test` runs everything.

The [docs](https://kpplang.vercel.app/docs/) are a part of the website: `website/docs.md` is the page about installing and commands, and the others are made from `GUIDE.md`.

`kpp run website/main.kpp` shows the website on this computer, and `kpp run website/main.kpp build <folder>` writes its files. The branch `gh-pages` holds the files that are online.

## License

[MIT](LICENSE): you may use, change, share and sell K++, as long as the copyright note stays with it.

K++ also contains packages by other people, all under licenses that allow this. [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) names them and has their notices, and `kpp licenses` shows it. After a change of the packages, `kpp run tools/notices.kpp` writes it again.

<p align="center">
  <img src="assets/logo.svg" width="56" alt="The K++ logo">
</p>
