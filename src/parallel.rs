//! `parallel_map`: the same as `map`, but on all processor cores.
//!
//! Values count their users without locks, so threads can't share them. Each thread has the whole
//! program for itself, copies the items it works on, and hands over results that nothing else uses.

use crate::ast::Item;
use crate::check;
use crate::diag::Span;
use crate::ir::Program;
use crate::jit;
use crate::memory;
use crate::rows::Rows;
use crate::runtime::{fail, Closure, Run, Value, Vm};
use crate::text::Text;
use crate::values::{Key, Map};
use std::cell::UnsafeCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

/// The other threads of a program. They end when it is dropped.
pub struct Pool(Vec<Sender<Arc<Job>>>);

impl Pool {
    pub fn start(items: &Arc<Vec<Item>>) -> Pool {
        let others = std::thread::available_parallelism().map_or(0, |n| n.get() - 1);
        let start = |_| {
            let (jobs, work) = channel();
            let items = items.clone();
            let thread = std::thread::Builder::new().stack_size(crate::STACK_SIZE);
            thread.spawn(move || worker(&items, work)).ok().map(|_| jobs)
        };
        Pool((0..others).map_while(start).collect())
    }
}

/// What one item led to: the text it printed, and its result.
struct Outcome {
    text: Vec<u8>,
    result: Run<Value>,
}

/// One use of `parallel_map`.
struct Job {
    /// These belong to the thread that started the job. Others only read them, and never the
    /// counts of their users, between `enter` and the end of `Inside`.
    items: *const [Value],
    captured: *const [(usize, Value)],
    function: usize,
    span: Span,
    quiet: bool,
    /// The next item that nobody works on, and how many to take at once.
    next: AtomicUsize,
    chunk: usize,
    /// The first item that failed. Later ones don't matter any more.
    failed: AtomicUsize,
    /// Each is written by the thread that took the item.
    results: Vec<UnsafeCell<Option<Outcome>>>,
    /// Whether the job is over, and how many other threads work on it.
    state: Mutex<(bool, usize)>,
    left: Condvar,
}

// The comments above say why this works.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

struct Inside<'a>(&'a Job);

impl Job {
    /// `None` if this thread comes too late to help.
    fn enter(&self) -> Option<Inside<'_>> {
        let mut state = self.state.lock().expect("nothing fails while it is locked");
        if state.0 {
            return None;
        }
        state.1 += 1;
        Some(Inside(self))
    }

    /// Lets no more threads in and waits until all have left.
    fn close(&self) {
        let mut state = self.state.lock().expect("nothing fails while it is locked");
        state.0 = true;
        while state.1 > 0 {
            state = self.left.wait(state).expect("nothing fails while it is locked");
        }
    }
}

/// The items must stay until the other threads are done with them, whatever happens in this one.
struct Closing<'a>(&'a Job);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        self.0.state.lock().expect("nothing fails while it is locked").1 -= 1;
        self.0.left.notify_all();
    }
}

fn worker(items: &[Item], jobs: Receiver<Arc<Job>>) {
    let _kept = memory::keep();
    // The same items were checked before.
    let Ok((p, _)) = check::check(items) else { return };
    let mut vm = Vm::for_worker(&p);
    for job in jobs {
        // Preparing takes the longest, and nobody has to wait for it here.
        compiled(&p, job.function);
        let Some(_inside) = job.enter() else { continue };
        let captured = unsafe { &*job.captured }.iter().map(|(slot, v)| (*slot, copy(&vm, v))).collect();
        let f = Value::Fn(Rc::new(vm.closure(p.function(job.function).clone(), captured)));
        vm.quiet = job.quiet;
        work(&mut vm, &job, &f, |vm, v| copy(vm, v), |v| {
            unshare(v);
        });
    }
}

fn compiled(p: &Program, function: usize) {
    let f = p.function(function);
    if f.entry.get().is_null() {
        jit::compile(p, std::iter::once(&**f)).unwrap_or_else(|_| panic!("`{}` was compiled before", f.name));
    }
}

/// Takes items until none are left.
fn work<'p>(vm: &mut Vm<'p>, job: &Job, f: &Value, get: impl Fn(&Vm<'p>, &Value) -> Value, done: impl Fn(&mut Value)) {
    let items = unsafe { &*job.items };
    loop {
        let start = job.next.fetch_add(job.chunk, Ordering::Relaxed);
        for i in start..(start + job.chunk).min(items.len()) {
            // Everything before the first failure still has to be done.
            if i > job.failed.load(Ordering::Relaxed) {
                return;
            }
            let item = get(vm, &items[i]);
            let outer = vm.capture.replace(vec![]);
            let mut result = call(vm, f, item, job.span);
            let text = std::mem::replace(&mut vm.capture, outer).unwrap_or_default();
            match &mut result {
                Ok(v) => done(v),
                Err(_) => drop(job.failed.fetch_min(i, Ordering::Relaxed)),
            }
            unsafe { *job.results[i].get() = Some(Outcome { text, result }) };
        }
        if start >= items.len() {
            return;
        }
    }
}

fn call(vm: &mut Vm, f: &Value, item: Value, span: Span) -> Run<Value> {
    let v = vm.call_closure(f, &mut [item], span)?;
    if v.has_fn() {
        return fail(span, "the results of `parallel_map` can't contain functions");
    }
    Ok(v)
}

pub fn map(vm: &mut Vm, items: &[Value], f: &Value, span: Span) -> Run<Value> {
    let Value::Fn(c) = f else { unreachable!("only functions are called, not {f:?}") };
    let mut shapes = false;
    let mut look = |c: &Closure| {
        shapes |= c.func.takes_shapes;
        c.func.uses.first().copied()
    };
    if let Some(s) = in_functions(f, &mut look).or_else(|| items.iter().find_map(|v| in_functions(v, &mut look))) {
        return fail(span, format!("a function here uses `{}`, but other processor cores can't use services", vm.service_name(s)));
    }
    // The numbers of shapes are only known in this thread.
    let pool = if items.len() < 2 || shapes { None } else { vm.pool() };
    let Some(Pool(threads)) = pool.filter(|p| !p.0.is_empty()) else {
        let all = items.iter().map(|v| call(vm, f, v.clone(), span)).collect::<Run<Vec<_>>>()?;
        return Ok(Value::list(all));
    };
    let job = Arc::new(Job {
        items,
        captured: &*c.captured,
        function: c.func.number.get(),
        span,
        quiet: vm.quiet,
        next: AtomicUsize::new(0),
        // Small enough that no thread has much left when the others are done.
        chunk: (items.len() / (threads.len() + 1) / 16).clamp(1, 1024),
        failed: AtomicUsize::new(usize::MAX),
        results: items.iter().map(|_| UnsafeCell::new(None)).collect(),
        state: Mutex::new((false, 0)),
        left: Condvar::new(),
    });
    for t in threads.iter().take(items.len() - 1) {
        // One that has stopped just doesn't help.
        let _ = t.send(job.clone());
    }
    let closing = Closing(&job);
    work(vm, &job, f, |_, v| v.clone(), |_| {});
    drop(closing);
    // All of them, because a thread that comes too late may be the last to let go of the job.
    let all: Vec<_> = job.results.iter().map(|r| unsafe { (*r.get()).take() }).collect();
    let mut out = Vec::with_capacity(all.len());
    for one in all {
        let Some(one) = one else { return fail(span, "a processor core stopped") };
        vm.write(&one.text);
        out.push(one.result?);
    }
    Ok(Value::list(out))
}

/// What `look` finds first in the functions inside this value.
fn in_functions(v: &Value, look: &mut impl FnMut(&Closure) -> Option<usize>) -> Option<usize> {
    match v {
        Value::Fn(c) => look(c).or_else(|| c.captured.iter().find_map(|(_, v)| in_functions(v, look))),
        Value::Some(v) => in_functions(v, look),
        Value::List(vs) => vs.iter().find_map(|v| in_functions(v, look)),
        Value::Struct(_, vs) | Value::Variant(_, _, vs) => vs.iter().find_map(|v| in_functions(v, look)),
        Value::Map(m) => {
            let mut found = None;
            m.all(|k, v| {
                found = in_functions(k, look).or_else(|| in_functions(v, look));
                found.is_none()
            });
            found
        }
        _ => None,
    }
}

/// A copy of a value from another thread, which only reads it.
fn copy(vm: &Vm, v: &Value) -> Value {
    let all = |vs: &[Value]| vs.iter().map(|v| copy(vm, v)).collect::<Vec<_>>();
    match v {
        Value::Int(i) => Value::Int(*i),
        Value::Float(f) => Value::Float(*f),
        Value::Bool(b) => Value::Bool(*b),
        Value::Unit => Value::Unit,
        Value::None => Value::None,
        Value::Str(s) => Value::Str(Text::from(s.as_str())),
        Value::Some(v) => Value::Some(Rc::new(copy(vm, v))),
        Value::List(vs) => Value::List(Rc::new(all(vs))),
        Value::Ints(vs) => Value::Ints(Rc::new(Vec::clone(vs))),
        Value::Reals(vs) => Value::Reals(Rc::new(Vec::clone(vs))),
        Value::Bools(vs) => Value::Bools(Rc::new(Vec::clone(vs))),
        Value::Rows(vs) => Value::Rows(Rc::new(Rows::clone(vs))),
        Value::Map(m) => {
            let mut new = Map::default();
            m.all(|k, v| {
                new.set(&Key(copy(vm, k)), copy(vm, v));
                true
            });
            Value::Map(Rc::new(new))
        }
        Value::Fn(c) => {
            compiled(vm.program(), c.func.number.get());
            let captured = c.captured.iter().map(|(slot, v)| (*slot, copy(vm, v))).collect();
            Value::Fn(Rc::new(vm.closure(vm.program().function(c.func.number.get()).clone(), captured)))
        }
        Value::Struct(id, vs) => Value::Struct(*id, all(vs).into()),
        Value::Variant(i, id, vs) => Value::Variant(*i, *id, all(vs).into()),
        Value::Bytes(b) => Value::Bytes(Rc::new(Vec::clone(b))),
        Value::Floats(f) => Value::Floats(Rc::new(Vec::clone(f))),
    }
}

/// Copies the parts of a value that something else uses too. Then it can move to another thread.
fn unshare(v: &mut Value) {
    match v {
        Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Unit | Value::None => {}
        Value::Str(s) => s.own(),
        Value::Some(v) => unshare(Rc::make_mut(v)),
        Value::List(vs) => Rc::make_mut(vs).iter_mut().for_each(unshare),
        Value::Ints(vs) => drop(Rc::make_mut(vs)),
        Value::Reals(vs) => drop(Rc::make_mut(vs)),
        Value::Bools(vs) => drop(Rc::make_mut(vs)),
        Value::Rows(vs) => drop(Rc::make_mut(vs)),
        Value::Map(m) => {
            let mut new = Map::default();
            m.all(|k, v| {
                let (mut k, mut v) = (k.clone(), v.clone());
                unshare(&mut k);
                unshare(&mut v);
                new.set(&Key(k), v);
                true
            });
            *m = Rc::new(new);
        }
        Value::Struct(_, vs) | Value::Variant(_, _, vs) => vs.own_mut().iter_mut().for_each(unshare),
        Value::Bytes(b) => drop(Rc::make_mut(b)),
        Value::Floats(f) => drop(Rc::make_mut(f)),
        Value::Fn(_) => unreachable!("results have no functions"),
    }
}
