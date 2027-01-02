# K++

A small, fast programming language. This file is for AI agents that work here.

## Writing K++ programs (`.kpp`)

You have not seen this language before. Run `bin/kpp guide` first: two pages that are enough for most programs.

- `bin/kpp guide <topic>` tells more: types, errors, methods, lists, services, json, libraries (dates, patterns, csv, math, collections, text, terminal), database, native (C, C++, Rust libraries), python, pages, web, ai, security, learning, bits, cores, tests. `bin/kpp guide <word>` finds where a word is explained.
- `bin/kpp check x.kpp` finds mistakes and says what to write instead. Then `bin/kpp test x.kpp` and `bin/kpp run x.kpp`.
- `examples/` has whole programs.

In another project, copy this section into its `AGENTS.md`, with the full path of `kpp.exe`, or `kpp` on Linux.

## Working on K++ itself (Rust)

- "How it works" in README.md says which file does what.
- `cargo test` runs everything. If linking fails because the path is too long, set `CARGO_TARGET_DIR` to a short folder.
- `build.ps1` makes `bin/kpp.exe`, and `build.sh` makes `bin/kpp` on Linux.
- Code for one system is in `dll.rs`, `elf.rs`, `crash.rs`, `foreign.rs` (how structs travel), `mcp.rs` and `window.rs`. Change both sides.
- A change of the language also belongs in GUIDE.md. Its programs are run by the tests. The part before "## Topics" must stay short, because small AI models read it whole.
- The docs on the website are made from GUIDE.md, one page for each topic: a new topic needs a line in `shelves()` in `website/docs.kpp`. Commands are described in `website/docs.md`, whose examples are run by the tests too.
- Libraries are in `src/lib/` and written in K++. A new one goes into `LIBRARIES` in `src/main.rs` and gets a topic in GUIDE.md and tests in `tests/libraries.rs`. No two libraries may share a public name.
- The extension for VS Code is in `editors/vscode`. A new keyword or built-in type also goes into its `kpp.tmLanguage.json`.
- When something from another language is a common mistake, add a hint to `habit`, `type_habit` or `method_habit` in `src/diag.rs` instead of a rule to the guide.
