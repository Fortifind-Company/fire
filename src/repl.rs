//! The interactive prompt.

use crate::ast::Item;
use crate::check::{self, Type, Var};
use crate::diag::{Diag, Sources};
use crate::files::Files;
use crate::runtime::{RunError, Vm, Value};
use crate::{crash, jit, lexer, load_imports, parser, prelude, show_error};
use std::collections::HashSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

const HELP: &str = "\
Type an expression to see its value, or `let`, `fn`, `struct` and so on to define things.
Unfinished code continues on the next line. An empty line gives up on it.
  :help    show this message
  :reset   forget everything
  :quit    leave
";

struct Session {
    sources: Sources,
    items: Vec<Item>,
    vars: Vec<Var>,
    values: Vec<Value>,
    imported: HashSet<PathBuf>,
}

impl Session {
    fn new() -> Session {
        let mut sources = Sources::default();
        let items = prelude(&mut sources);
        Session { sources, items, vars: vec![], values: vec![], imported: HashSet::new() }
    }

    /// Runs one input. An error with `at_eof` set means it isn't complete yet.
    fn input(&mut self, text: &str) -> Result<(), Diag> {
        let id = self.sources.add("<repl>", text);
        let mut p = parser::Parser::new(lexer::lex(self.sources.text(id), id)?);
        if p.at_item() {
            let new = p.items().map_err(|mut e| e.remove(0))?;
            return self.define(new);
        }
        let body = p.stmts("")?;
        let (program, defs) = check::check(&self.items).map_err(|mut e| e.remove(0))?;
        let (code, vars, ty) = check::check_repl(&defs, &body, &self.vars, self.values.len())?;
        // Function values in variables keep using this code, so it stays around.
        let (program, code) = (&*Box::leak(Box::new(program)), &*Box::leak(Box::new(code)));
        for l in program.libraries.values() {
            // Next to the file, or for what was typed in here, in this folder.
            let _ = l.folder.set(Path::new(self.sources.name(l.span)).parent().map(Path::to_path_buf));
        }
        if !program.libraries.is_empty() {
            crash::watch(program, &self.sources);
        }
        jit::compile(program, std::iter::once(code))?;
        let report = |e: &RunError| eprint!("{}", show_error(&self.sources, e));
        let mut vm = Vm::new(program, u32::MAX);
        vm.report = Some(&report);
        let mut values = self.values.clone();
        match vm.run_repl(code, &mut values) {
            Ok(v) => {
                if !matches!(ty, Type::Unit | Type::Never) {
                    println!("{}: {}", vm.repr(&v), defs.show(&ty));
                }
                self.values = values;
                self.vars = vars;
            }
            // Variables keep the values they had before this input.
            Err(e) => eprint!("{}", show_error(&self.sources, &e)),
        }
        Ok(())
    }

    fn define(&mut self, new: Vec<Item>) -> Result<(), Diag> {
        let mut items = self.items.clone();
        let mut imported = self.imported.clone();
        let mut loaded = Vec::new();
        let mut new = new;
        for name in new.iter_mut().filter_map(Item::name_mut) {
            if name.private {
                return Err(Diag::new(name.span, "`private` only works in files"));
            }
        }
        load_imports(&Files::default(), &mut self.sources, new, Path::new(""), &mut imported, &mut loaded)
            .map_err(|mut e| e.remove(0))?;
        for item in loaded {
            if let Item::Test { span, .. } = item {
                return Err(Diag::new(span, "tests don't run here").help("put them in a file and use `fire test`"));
            }
            // A function can be replaced. Types can't, because variables may already use them.
            let old = match &item {
                Item::Fn(f) => {
                    items.iter().position(|i| matches!(i, Item::Fn(o)
                        if o.sig.name.text == f.sig.name.text && !o.sig.name.private && !f.sig.name.private))
                }
                _ => None,
            };
            match old {
                // Function values were checked against the function as it was.
                Some(_) if self.values.iter().any(Value::has_fn) => {
                    let Item::Fn(f) = &item else { unreachable!("only functions are replaced") };
                    return Err(Diag::new(f.sig.name.span, "can't replace a function while a variable holds a function value")
                        .help("start over with :reset"));
                }
                Some(i) => items[i] = item,
                None => items.push(item),
            }
        }
        check::check(&items).map_err(|mut e| e.remove(0))?;
        self.items = items;
        self.imported = imported;
        Ok(())
    }
}

pub fn start() {
    let interactive = std::io::stdin().is_terminal();
    let mut session = Session::new();
    if interactive {
        println!("Fire {}. Type :help for help or :quit to leave.", env!("CARGO_PKG_VERSION"));
    }
    let mut pending = String::new();
    loop {
        if interactive {
            print!("{}", if pending.is_empty() { "fire> " } else { "  ... " });
            let _ = std::io::stdout().flush();
        }
        let mut line = String::new();
        // The lock is dropped here so that Console.read_line can use the input too.
        let ended = !matches!(std::io::stdin().lock().read_line(&mut line), Ok(n) if n > 0);
        if pending.is_empty() {
            match line.trim() {
                ":quit" | ":q" => return,
                ":help" => {
                    print!("{HELP}");
                    continue;
                }
                ":reset" => {
                    session = Session::new();
                    continue;
                }
                "" if !ended => continue,
                _ => {}
            }
        }
        let give_up = ended || line.trim().is_empty();
        pending.push_str(&line);
        if !pending.trim().is_empty() {
            match session.input(&pending) {
                Err(d) if d.at_eof && !give_up => continue,
                Err(d) => eprint!("{}", session.sources.render(&d)),
                Ok(()) => {}
            }
        }
        pending.clear();
        if ended {
            return;
        }
    }
}
