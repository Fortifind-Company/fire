//! The `kpp` command.

mod ahead;
mod ast;
mod bytes;
mod check;
mod crash;
mod crypto;
mod database;
mod desktop;
mod diag;
mod dll;
#[cfg(unix)]
mod elf;
mod exhaustive;
mod files;
mod foreign;
mod gen;
mod guide;
mod ir;
mod jit;
mod json;
mod known;
mod lexer;
mod matrix;
mod mcp;
mod memory;
mod moves;
mod parallel;
mod parser;
mod repl;
mod rows;
mod runtime;
mod setup;
mod start;
mod state;
mod system;
mod text;
mod values;
mod web;
mod window;

use ast::Item;
use diag::{Diag, Sources};
use files::Files;
use runtime::{Vm, RunError, Value};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

/// Programs make many small values, and this is much faster at that than the Windows allocator.
#[global_allocator]
static ALLOCATOR: memory::Memory = memory::Memory;

const HELP: &str = "\
The K++ programming language

Usage:
  kpp                      start the REPL
  kpp run <file> [args]    check a program and run its `main`
  kpp test <file> [text]   run its tests, or only those with `text` in the name
  kpp check <file>         look for errors without running anything
  kpp new [kind] [file]    start with a template: landing, dashboard, settings or editor
  kpp build <file> [app]   make a program that runs on computers without K++
  kpp guide [topic]        how to write K++, on two pages. A topic, such as `web` or `sort_by`,
                           tells more, and `all` everything
  kpp mcp                  let AI apps such as Claude and Cursor use K++
  kpp setup                let Windows know .kpp files: their icon, and what opens them.
                           `kpp setup remove` takes it back
  kpp licenses             show the license of K++ and of the packages inside
  kpp help                 show this message
  kpp version              show the version
";

/// They have to come along with every copy of K++, so also with every app.
const LICENSES: [&str; 2] = [include_str!("../LICENSE"), include_str!("../THIRD-PARTY-NOTICES.txt")];

/// What shows them in an app, whose other arguments are all for its program.
const APP_LICENSES: &str = "--kpp-licenses";

/// More at once wouldn't help anyone, and fills the memory of a small AI model.
const MAX_ERRORS: usize = 10;

/// Deep recursion in K++ code uses this stack. It is reserved, not used up front.
const STACK_SIZE: usize = 1 << 30;

fn main() -> ExitCode {
    let thread = std::thread::Builder::new().stack_size(STACK_SIZE).spawn(start);
    match thread.map(|t| t.join()) {
        Ok(Ok(code)) => {
            desktop::leave(code == ExitCode::SUCCESS);
            code
        }
        Ok(Err(_)) => ExitCode::from(101),
        Err(e) => {
            eprintln!("error: can't start: {e}");
            ExitCode::FAILURE
        }
    }
}

fn start() -> ExitCode {
    let _kept = memory::keep();
    files::show_colors();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    if let Some((main, files)) = files::own_app() {
        let ok = if args == [APP_LICENSES] { licenses() } else { run(&files, &main, &args, u32::MAX) };
        keep_window();
        return if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let disk = Files::default();
    let ok = match args.as_slice() {
        [] | ["repl"] => {
            repl::start();
            true
        }
        ["run", file, args @ ..] => run(&disk, file, args, u32::MAX),
        // What "Run with K++" in the Explorer does.
        ["run-window", file] => {
            let ok = run(&disk, file, &[], u32::MAX);
            keep_window();
            ok
        }
        ["test", file] => test(&disk, file, "", check::LIBRARIES),
        ["test", file, filter] => test(&disk, file, filter, check::LIBRARIES),
        ["build", file] => build(file, None),
        ["build", file, app] => build(file, Some(app)),
        ["new"] => templates(),
        ["new", kind] => new(kind, None),
        ["new", kind, file] => new(kind, Some(file)),
        ["check", file] => check(&disk, file),
        ["mcp", args @ ..] => return mcp::serve(args),
        ["mcp-job"] => return mcp::job(),
        ["guide", topics @ ..] => {
            let (text, found) = guide::about(&topics.join(" "));
            println!("{text}");
            found
        }
        ["setup"] => tell(setup::add()),
        ["setup", "remove"] => tell(setup::remove()),
        ["licenses" | "license"] | [APP_LICENSES] => licenses(),
        ["help" | "--help" | "-h"] => {
            print!("{HELP}");
            true
        }
        ["version" | "--version" | "-V"] => {
            println!("kpp {}", env!("CARGO_PKG_VERSION"));
            true
        }
        _ => {
            eprint!("{HELP}");
            return ExitCode::from(2);
        }
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// After a double click the window would close before anyone can read what is in it.
fn keep_window() {
    if files::owns_console() {
        println!("\nPress Enter to close this window.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

fn tell(result: Result<String, String>) -> bool {
    match &result {
        Ok(text) => println!("{text}"),
        Err(e) => eprintln!("error: {e}"),
    }
    result.is_ok()
}

fn licenses() -> bool {
    // Whoever reads this may stop early, as `more` does.
    let _ = writeln!(std::io::stdout(), "{}", LICENSES.map(str::trim_end).join("\n\n\n"));
    true
}

/// The items every program starts with. The files here are the `diag::BUILT_IN` first ones.
fn prelude(sources: &mut Sources) -> Vec<Item> {
    let items = parse(sources, "<prelude>", include_str!("prelude.kpp")).expect("the prelude parses");
    // Their texts come when a program imports them.
    for (name, _) in LIBRARIES {
        sources.add(name, "");
    }
    items
}

/// Programs to start with: their name, what they are for, and their text.
const TEMPLATES: [(&str, &str, &str); 4] = [
    ("landing", "a website for a product, with prices and questions", include_str!("../templates/landing.kpp")),
    ("dashboard", "numbers, a chart and lists, as a desktop app or website", include_str!("../templates/dashboard.kpp")),
    ("settings", "a desktop app with settings that are kept in a file", include_str!("../templates/settings.kpp")),
    ("editor", "a desktop app for text files, with menus and dialogs", include_str!("../examples/notes.kpp")),
];

fn templates() -> bool {
    println!("Start with one of these, as in `kpp new dashboard`:\n");
    for (name, about, _) in TEMPLATES {
        println!("  {name:10} {about}");
    }
    true
}

/// Writes a template into a new file.
fn new(kind: &str, file: Option<&str>) -> bool {
    let Some((name, _, text)) = TEMPLATES.iter().find(|t| t.0 == kind) else {
        eprintln!("error: there is no template `{kind}`");
        templates();
        return false;
    };
    let file = file.map_or(format!("{name}.kpp"), str::to_string);
    let file = if file.ends_with(".kpp") { file } else { file + ".kpp" };
    let stem = Path::new(&file).file_stem().unwrap_or_default().to_string_lossy();
    // The lines at the top that say how to run it name the new file.
    let text = text.replace("examples/notes.kpp", &file).replace("notes.exe", &format!("{stem}.exe")).replace("notes.png", &format!("{stem}.png"));
    let text = text.replace(&format!(" {name}.kpp"), &format!(" {file}"));
    let made = std::fs::File::create_new(&file).and_then(|mut f| f.write_all(text.as_bytes()));
    match &made {
        Ok(_) => println!("made {file}\n\nTry it with: kpp run {file}"),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => eprintln!("error: {file} is there already, and stays as it is"),
        Err(e) => eprintln!("error: can't write {file}: {e}"),
    }
    made.is_ok()
}

/// The names in these files give way to those of a program.
const _: () = assert!(LIBRARIES.len() as u32 + 1 == diag::BUILT_IN);

/// `import "ui"` adds a library that is part of K++ and written in it.
const LIBRARIES: [(&str, fn() -> String); 14] = [
    ("ui", ui_library),
    ("crypto", || include_str!("crypto.kpp").to_string()),
    ("learn", || include_str!("learn.kpp").to_string()),
    ("dates", || include_str!("lib/dates.kpp").to_string()),
    ("patterns", || include_str!("lib/patterns.kpp").to_string()),
    ("csv", || include_str!("lib/csv.kpp").to_string()),
    ("math", || include_str!("lib/math.kpp").to_string()),
    ("collections", || include_str!("lib/collections.kpp").to_string()),
    ("text", || include_str!("lib/text.kpp").to_string()),
    ("terminal", || include_str!("lib/terminal.kpp").to_string()),
    ("memory", || include_str!("lib/memory.kpp").to_string()),
    ("python", || include_str!("lib/python.kpp").to_string()),
    ("desktop", || include_str!("lib/desktop.kpp").to_string()),
    ("database", || include_str!("lib/database.kpp").to_string()),
];

/// The library that declares this function or type, for a program that doesn't import it.
pub fn library_with(name: &str) -> Option<&'static str> {
    let declares = |line: &str| {
        let what = ["fn ", "struct ", "enum ", "service ", "layer "].iter().find_map(|k| line.strip_prefix(k));
        what.and_then(|l| l.strip_prefix(name)).is_some_and(|l| !l.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    };
    LIBRARIES.iter().find(|(_, text)| text().lines().any(declares)).map(|(library, _)| *library)
}

/// What to do about an import that isn't there.
fn missing_import(path: &str) -> Option<String> {
    let own = path.ends_with(".kpp");
    let instead = match path.trim_end_matches(".kpp") {
        "re" | "regex" | "regexp" => "patterns",
        "datetime" | "date" | "time" | "calendar" => "dates",
        "statistics" | "stats" | "maths" | "numpy" | "numbers" => "math",
        "sets" | "set" | "queue" | "heapq" | "itertools" | "graph" => "collections",
        "strings" | "string" | "str" => "text",
        "argparse" | "cli" | "colors" | "console" | "rich" => "terminal",
        "hashlib" | "secrets" | "bcrypt" | "security" => "crypto",
        "html" | "web" | "pages" | "react" => "ui",
        "torch" | "learning" | "ml" => "learn",
        "sqlite" | "sqlite3" | "sql" | "db" | "databases" | "sqlalchemy" | "rusqlite" | "better-sqlite3" | "orm" => "database",
        name => name,
    };
    if LIBRARIES.iter().any(|(name, _)| *name == instead) {
        return Some(format!("write `import \"{instead}\"`, which comes with K++"));
    }
    if let Some(name) = path.strip_suffix(".fire") {
        return Some(format!("K++ was called Fire before, and its files end with `.kpp` now: `import \"{name}.kpp\"`"));
    }
    let names: Vec<String> = LIBRARIES.iter().map(|(name, _)| format!("`{name}`")).collect();
    (!own).then(|| format!("what comes with K++ is {}; your own files end with `.kpp`", names.join(" ")))
}

/// The style and script of its pages are texts in it.
fn ui_library() -> String {
    let text = |t: &str| {
        // Every page has these in it, so notes and spaces at the start of lines stay out.
        let lines = t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with("/*"));
        let short = lines.collect::<Vec<_>>().join("\n");
        short.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$")
    };
    include_str!("ui/ui.kpp")
        .replace("@ui.css", &text(include_str!("ui/ui.css")))
        .replace("@ui.js", &text(include_str!("ui/ui.js")))
}

fn parse(sources: &mut Sources, name: &str, text: &str) -> Result<Vec<Item>, Vec<Diag>> {
    let id = sources.add(name, text);
    parse_source(sources, id)
}

fn parse_source(sources: &Sources, id: u32) -> Result<Vec<Item>, Vec<Diag>> {
    parser::Parser::new(lexer::lex(sources.text(id), id).map_err(|d| vec![d])?).items()
}

/// Puts the items of imported files in place of the imports. Each file is loaded once,
/// so files can import each other. `main` and the tests of imported files are left out.
fn load_imports(
    files: &Files,
    sources: &mut Sources,
    items: Vec<Item>,
    dir: &Path,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<Item>,
) -> Result<(), Vec<Diag>> {
    for item in items {
        let Item::Import { path, span } = item else {
            out.push(item);
            continue;
        };
        if let Some(i) = LIBRARIES.iter().position(|(name, _)| *name == path) {
            if seen.insert(PathBuf::from(&path)) {
                let id = i as u32 + 1;
                sources.fill(id, &LIBRARIES[i].1());
                out.extend(parse_source(sources, id)?);
            }
            continue;
        }
        let file = dir.join(&path);
        let (id, text) =
            files.read(&file).map_err(|e| {
                let mut d = Diag::new(span, format!("can't import {}: {e}", file.display()));
                d.help = missing_import(&path);
                vec![d]
            })?;
        if !seen.insert(id) {
            continue;
        }
        let mut inner = parse(sources, &file.display().to_string(), &text)?;
        inner.retain(|i| match i {
            Item::Test { .. } => false,
            Item::Fn(f) => f.sig.name.text != "main",
            _ => true,
        });
        load_imports(files, sources, inner, file.parent().unwrap_or(dir), seen, out)?;
    }
    Ok(())
}

/// Reads and checks a file, printing any errors.
fn load(files: &Files, file: &str) -> Option<(ir::Program, Sources)> {
    let path = Path::new(file);
    let (id, text) = match files.read(path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: can't read {file}: {e}");
            return None;
        }
    };
    let mut sources = Sources::default();
    let mut items = prelude(&mut sources);
    let mut seen = HashSet::from([id]);
    let loaded = parse(&mut sources, file, &text).and_then(|own| {
        load_imports(files, &mut sources, own, path.parent().unwrap_or(Path::new("")), &mut seen, &mut items)
    });
    let checked = loaded.and_then(|_| check::check(&items)).and_then(|(p, defs)| defs.check_sql().map(|_| p));
    let errs = match checked {
        Ok(mut p) => {
            p.items = Some(Arc::new(items));
            for l in p.libraries.values() {
                let _ = l.folder.set(files.folder_of(sources.name(l.span)));
            }
            return Some((p, sources));
        }
        Err(errs) => errs,
    };
    show_errors(&errs, &sources);
    None
}

fn show_errors(errs: &[Diag], sources: &Sources) {
    let shown: Vec<String> = errs.iter().take(MAX_ERRORS).map(|d| sources.render(d)).collect();
    eprint!("{}", shown.join("\n"));
    if errs.len() > MAX_ERRORS {
        eprintln!("\nand {} more errors", errs.len() - MAX_ERRORS);
    }
}

fn check(files: &Files, file: &str) -> bool {
    let Some((p, sources)) = load(files, file) else { return false };
    let mut errs: Vec<Diag> = p.libraries.values().flat_map(|l| dll::check(l)).collect();
    if errs.is_empty() {
        println!("{file}: no errors");
        return true;
    }
    errs.sort_by_key(|d| (d.span.src, d.span.start));
    show_errors(&errs, &sources);
    false
}

fn show_error(sources: &Sources, e: &RunError) -> String {
    let mut out = sources.render(&e.diag);
    for (name, span) in &e.trace {
        out.push_str(&format!("  in `{name}`, called at {}\n", sources.location(*span)));
    }
    out
}

fn compile<'p>(p: &'p ir::Program, sources: &Sources, roots: impl Iterator<Item = &'p ir::Func>) -> bool {
    jit::compile(p, roots).map_err(|d| eprint!("{}", sources.render(&d))).is_ok()
}

fn main_of(p: &ir::Program, file: &str) -> Option<usize> {
    if p.main.is_none() {
        eprintln!("error: {file} has no `main` function\n  help: add `fn main() {{ ... }}`, or use `kpp test`");
    }
    p.main
}

/// Makes a program out of a file and everything it imports.
fn build(file: &str, app: Option<&str>) -> bool {
    let path = Path::new(file);
    let Some(name) = path.file_name() else {
        eprintln!("error: {file} isn't a file");
        return false;
    };
    // Only names below the folder of the program go into the app, not where it is on this computer.
    let files = Files::in_folder(path.parent().unwrap_or(Path::new("")));
    let name = name.to_string_lossy();
    let Some((p, sources)) = load(&files, &name) else { return false };
    let Some(main) = main_of(&p, file) else { return false };
    if !compile(&p, &sources, std::iter::once(&*p.fns[main])) {
        return false;
    }
    let mut to = PathBuf::from(app.map_or(path.with_extension("").file_name().unwrap_or_default(), OsStr::new));
    if to.extension().is_none() {
        to.set_extension(std::env::consts::EXE_EXTENSION);
    }
    // An app with a window of its own needs no console.
    let windowed = p.main_needs.iter().any(|(s, _)| check::REAL_NAMES.get(*s).is_some_and(|n| ["Window", "Desktop"].contains(n)));
    match files.write_app(&to, windowed, files.icon(&name)) {
        Ok(()) => println!("made {}", to.display()),
        Err(e) => {
            eprintln!("error: {e}");
            return false;
        }
    }
    take_libraries(&p, &to)
}

/// Copies the libraries that lie next to the program to where the app looks for them.
fn take_libraries(p: &ir::Program, app: &Path) -> bool {
    let folder = app.parent().unwrap_or(Path::new(""));
    let mut names: Vec<&ir::Library> = p.libraries.values().map(|l| &**l).collect();
    names.sort_by_key(|l| &l.name);
    names.dedup_by_key(|l| &l.name);
    for l in names {
        match dll::own_file(l) {
            Ok(Some((from, name))) => {
                let to = folder.join(name);
                let same = |a: &Path, b: &Path| a.canonicalize().ok().is_some_and(|a| Some(a) == b.canonicalize().ok());
                if same(&from, &to) {
                    continue;
                }
                let made = to.parent().map_or(Ok(()), std::fs::create_dir_all);
                if let Err(e) = made.and_then(|_| std::fs::copy(&from, &to)) {
                    eprintln!("error: can't copy {} to {}: {e}", from.display(), to.display());
                    return false;
                }
                println!("copied {}, which it needs next to it", to.display());
            }
            Ok(None) => {}
            Err(p) => {
                eprintln!("warning: {}\n  help: {}", p.msg, p.help);
            }
        }
    }
    true
}

/// Runs a program with the built-in services in `real`, which has one bit for each.
fn run(files: &Files, file: &str, args: &[&str], real: u32) -> bool {
    let Some((p, sources)) = load(files, file) else { return false };
    let Some(main) = main_of(&p, file) else { return false };
    if let Some((service, span)) = p.main_needs.iter().find(|(s, _)| real & check::service_bit(*s) == 0) {
        let name = &p.service_names[*service];
        let help = match p.libraries.contains_key(service) {
            true => runtime::NO_LIBRARIES.to_string(),
            false => format!("try it with a layer in a `test`, or ask the person to connect K++ with `kpp mcp --allow {name}`"),
        };
        let error = Diag::new(*span, format!("this program isn't allowed to use `{name}`")).help(help);
        eprint!("{}", sources.render(&error));
        return false;
    }
    if !compile(&p, &sources, std::iter::once(&*p.fns[main])) {
        return false;
    }
    if !p.libraries.is_empty() {
        crash::watch(&p, &sources);
    }
    let _ = desktop::PROGRAM.set(desktop::Program { icon: files.icon(file), is_app: files.is_app() });
    let report = |e: &RunError| eprint!("{}", show_error(&sources, e));
    let mut vm = Vm::new(&p, real);
    vm.report = Some(&report);
    // A program from an AI can be stopped at any time, and what it wrote until then should be there.
    vm.flush_lines |= real != u32::MAX;
    vm.args = args.iter().map(|a| a.to_string()).collect();
    match vm.run(&p.fns[main], &[]) {
        Ok(_) => true,
        Err(e) => {
            let text = show_error(&sources, &e);
            eprint!("{text}");
            window::show_error(&text);
            false
        }
    }
}

const RUNS: usize = 100;
const MAX_SHRINKS: usize = 2000;

/// Runs a test with made-up inputs. On failure it looks for the simplest inputs that still fail.
/// The inputs are the same every time, so a failure can be repeated.
fn property(p: &ir::Program, t: &ir::Test, real: u32) -> Result<String, (String, Box<RunError>)> {
    let try_with = |args: &[Value]| {
        let mut vm = Vm::new(p, real);
        vm.quiet = true;
        vm.run(&t.func, args)
    };
    let mut rng = gen::Rng::new(1);
    for size in 0..RUNS {
        let mut args: Vec<Value> = t.params.iter().map(|(_, g)| g.make(&mut rng, size)).collect();
        let Err(mut error) = try_with(&args) else { continue };
        let mut tries = 0;
        'simpler: loop {
            for next in gen::one_simpler(&mut t.params.iter().map(|(_, g)| g).zip(&args)) {
                tries += 1;
                if tries > MAX_SHRINKS {
                    break 'simpler;
                }
                if let Err(e) = try_with(&next) {
                    (args, error) = (next, e);
                    continue 'simpler;
                }
            }
            break;
        }
        let show = Vm::new(p, 0);
        let inputs = t.params.iter().zip(&args).map(|((n, _), v)| format!("  with {n} = {}\n", show.repr(v)));
        return Err((inputs.collect(), error));
    }
    Ok(format!(" ({RUNS} runs)"))
}

/// Only libraries in other languages can be in `real`, because tests need no other real services.
fn test(files: &Files, file: &str, filter: &str, real: u32) -> bool {
    let Some((p, sources)) = load(files, file) else { return false };
    let tests: Vec<&ir::Test> = p.tests.iter().filter(|t| t.func.name.contains(filter)).collect();
    if !compile(&p, &sources, tests.iter().map(|t| &t.func)) {
        return false;
    }
    if !p.libraries.is_empty() {
        crash::watch(&p, &sources);
    }
    let (mut passed, mut failed) = (0, 0);
    for t in tests {
        let name = &t.func.name;
        // A new one each time, so tests can't affect each other.
        let result = if t.params.is_empty() {
            Vm::new(&p, real).run(&t.func, &[]).map(|_| String::new()).map_err(|e| (String::new(), e))
        } else {
            property(&p, t, real)
        };
        match result {
            Ok(note) => {
                println!("ok      {name}{note}");
                passed += 1;
            }
            Err((inputs, e)) => {
                println!("FAILED  {name}\n{inputs}{}", show_error(&sources, &e));
                failed += 1;
            }
        }
    }
    println!("{passed} passed, {failed} failed");
    failed == 0
}
