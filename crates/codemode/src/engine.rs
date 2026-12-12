//! The engine: runs one piece of code on its own thread in a fresh QuickJS
//! runtime, with the run's limits, its `Interrupt`, and the embedder's `Host`.
//!
//! How a run goes: the code (an async arrow function) is compiled and called;
//! every `jnana.<tool>(args)` it makes is queued as a step and returns a
//! promise. The engine runs JavaScript until it has nothing left to do (code
//! time counts), then takes the next queued step and awaits the host's answer
//! on this thread (code time doesn't count; Stop and the whole-run limit still
//! apply), settles that promise, and runs JavaScript again, until the
//! function's promise settles. Steps run one at a time, in the order the code
//! made them.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context as TaskContext, Poll, Wake, Waker};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use rquickjs::allocator::{Allocator, RustAllocator};
use rquickjs::context::EvalOptions;
use rquickjs::promise::PromiseState;
use rquickjs::{Context, Ctx, Function, Object, Promise, Runtime, Value as JsValue};
use serde_json::Value;

use crate::api::Api;
use crate::limits::{Control, Interrupt, LimitKind, Limits, StopBy};
use crate::outcome::{
    cap_result, Finished, HostError, RunError, RunOutcome, StepRef, LOG_CAP_BYTES,
};

const PRELUDE: &str = include_str!("prelude.js");

/// What the embedder gives a run: the tools behind `jnana.*`, and where log
/// lines go.
///
/// The future `call` returns is polled on the run's own thread by a small
/// executor that parks between polls: it must be woken by its own machinery
/// (a channel answered from the app, say), not need a reactor of the thread.
/// It is dropped, unfinished, when the run is stopped while awaiting it; the
/// embedder cancels what it stood for (the running statement, a waiting card).
pub trait Host: Send {
    /// Run `jnana.<tool>(args)` as step `step` (from 1) of the run.
    fn call(&self, step: u32, tool: &str, args: Value) -> LocalBoxFuture<'_, Result<Value, HostError>>;

    /// A `console.log` line, as the code writes it (also kept in the outcome's
    /// logs, up to 100 KB).
    fn log(&self, _line: &str) {}

    /// [`Host::call`] for a call made inside saved code that
    /// `codemode.run(name)` runs (`saved`: its name), so the embedder can
    /// tag the step with the saved code's hash. By default the same call.
    fn call_in(&self, step: u32, tool: &str, args: Value, saved: Option<&str>) -> LocalBoxFuture<'_, Result<Value, HostError>> {
        let _ = saved;
        self.call(step, tool, args)
    }
}

/// Runs code against an [`Api`] within [`Limits`].
#[derive(Clone, Debug)]
pub struct Engine {
    api: Arc<Api>,
    limits: Limits,
}

impl Engine {
    pub fn new(api: Api, limits: Limits) -> Self {
        Self {
            api: Arc::new(api),
            limits,
        }
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Start `code` on its own thread. Stop it with the handle's interrupt;
    /// await or join the handle for the outcome.
    pub fn start(&self, code: String, host: Box<dyn Host>) -> RunHandle {
        let interrupt = Interrupt::new();
        let (tx, rx) = oneshot::channel();
        let engine = self.clone();
        let run_interrupt = interrupt.clone();
        let spawned = thread::Builder::new()
            .name("codemode-run".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let finished = engine.run_blocking(&code, host.as_ref(), &run_interrupt);
                let _ = tx.send(finished);
            });
        match spawned {
            Ok(join) => RunHandle {
                interrupt,
                rx,
                thread: Some(join),
            },
            Err(e) => {
                let (tx, rx) = oneshot::channel();
                let _ = tx.send(internal_failure(format!("Jnana could not start the code run: {e}")));
                RunHandle {
                    interrupt,
                    rx,
                    thread: None,
                }
            }
        }
    }

    /// Run `code` on the calling thread until it ends. `start` uses this; tests
    /// and embedders with their own thread can call it directly.
    pub fn run_blocking(&self, code: &str, host: &dyn Host, interrupt: &Interrupt) -> Finished {
        let started = Instant::now();
        let ctl = interrupt.inner.clone();
        ctl.begin();
        let state = Rc::new(RefCell::new(State::default()));
        let outcome = self.run_inner(code, host, &ctl, &state);
        let steps = state.borrow().steps;
        Finished {
            outcome,
            steps,
            code_time: ctl.code_used(),
            elapsed: started.elapsed(),
        }
    }

    fn run_inner(&self, code: &str, host: &dyn Host, ctl: &Arc<Control>, state: &Rc<RefCell<State>>) -> RunOutcome {
        let limits = self.limits;
        // The heap is capped by Jnana's allocator (not QuickJS's own limit),
        // which says when it refused: the memory stop is then certain.
        let refused = Arc::new(AtomicBool::new(false));
        let rt = match Runtime::new_with_alloc(Capped { limit: limits.memory_bytes, used: 0, refused: refused.clone() }) {
            Ok(rt) => rt,
            Err(e) => return internal_error(format!("Jnana could not start JavaScript: {e}")),
        };
        let handler_ctl = ctl.clone();
        rt.set_interrupt_handler(Some(Box::new(move || handler_ctl.check(&limits).is_some())));
        let context = match Context::full(&rt) {
            Ok(c) => c,
            Err(rquickjs::Error::Allocation) => {
                return stopped(StopBy::Limit(LimitKind::Memory), &limits, None, Vec::new());
            }
            Err(e) => return internal_error(format!("Jnana could not start JavaScript: {e}")),
        };
        let end = context.with(|ctx| self.drive(ctx, code, host, ctl, state));
        // A run that failed after the allocator refused memory ran out of
        // it (QuickJS then often throws `null`: it can't allocate the error).
        let end = match end {
            End::Fail(_) if refused.load(Ordering::Relaxed) => {
                ctl.stop(StopBy::Limit(LimitKind::Memory));
                End::Stop(StopBy::Limit(LimitKind::Memory), None)
            }
            other => other,
        };
        let logs = state.borrow_mut().logs.finish(host);
        match end {
            End::Done(result, result_note) => RunOutcome::Completed {
                result,
                result_note,
                logs,
            },
            End::Fail(error) => match ctl.stopped() {
                // A stop that raced an error wins: the agent is told it was stopped.
                Some(by) => stopped(by, &limits, None, logs),
                None => RunOutcome::Error { error, logs },
            },
            End::Stop(by, during) => stopped(by, &limits, during, logs),
        }
    }

    fn drive<'js>(
        &self,
        ctx: Ctx<'js>,
        code: &str,
        host: &dyn Host,
        ctl: &Arc<Control>,
        state: &Rc<RefCell<State>>,
    ) -> End {
        let limits = self.limits;
        let settle = match self.install(&ctx, ctl, state) {
            Ok(f) => f,
            Err(e) => return classify(&ctx, e, ctl, Stage::Run),
        };

        // Compile: the code is a function expression.
        let source = format!("(\n{}\n)", code.trim().trim_end_matches(';').trim_end());
        let mut options = EvalOptions::default();
        options.strict = false;
        options.backtrace_barrier = true;
        options.filename = Some("code.js".into());
        ctl.code_start();
        let compiled: rquickjs::Result<JsValue> = ctx.eval_with_options(source, options);
        ctl.code_end();
        let compiled = match compiled {
            Ok(v) => v,
            Err(e) => {
                return match classify(&ctx, e, ctl, Stage::Compile) {
                    End::Fail(mut err) if err.code == "syntax_error" => {
                        if let Some(marker) = typescript_marker(code) {
                            err = RunError::new(
                                "bad_code",
                                format!("Code mode runs plain JavaScript only; this looks like TypeScript (`{marker}`)"),
                                Some("remove the type annotations, interfaces and `as` casts; codemode.describe's declarations are for reading only"),
                            );
                        }
                        End::Fail(err)
                    }
                    other => other,
                };
            }
        };
        let Ok(function) = compiled.get::<Function>() else {
            return End::Fail(RunError::new(
                "bad_code",
                "The code must be a function: async () => { …; return value; }",
                Some("pass one async arrow function as `code`; it is called with no arguments and its return value is the result"),
            ));
        };

        // Call it.
        ctl.code_start();
        let called: rquickjs::Result<JsValue> = function.call(());
        ctl.code_end();
        let returned = match called {
            Ok(v) => v,
            Err(e) => return classify(&ctx, e, ctl, Stage::Run),
        };
        let promise = match returned.get::<Promise>() {
            Ok(p) if returned.is_promise() => p,
            _ => return self.complete(&ctx, returned),
        };

        loop {
            ctl.code_start();
            let drained = ctx.drain_jobs();
            ctl.code_end();
            if let Err(job) = drained {
                let thrown = job.into_value(&ctx).unwrap_or_else(|_| JsValue::new_undefined(ctx.clone()));
                return from_thrown(&ctx, thrown, ctl, Stage::Run);
            }
            if let Some(by) = ctl.check(&limits) {
                return End::Stop(by, None);
            }
            state.borrow_mut().logs.forward(host);
            match promise.state() {
                PromiseState::Resolved => {
                    let value: rquickjs::Result<JsValue> = promise.result().unwrap_or(Err(rquickjs::Error::Unknown));
                    return match value {
                        Ok(v) => self.complete(&ctx, v),
                        Err(e) => classify(&ctx, e, ctl, Stage::Run),
                    };
                }
                PromiseState::Rejected => {
                    let value: rquickjs::Result<JsValue> = promise.result().unwrap_or(Err(rquickjs::Error::Unknown));
                    return match value {
                        Err(e) => classify(&ctx, e, ctl, Stage::Run),
                        Ok(v) => from_thrown(&ctx, v, ctl, Stage::Run),
                    };
                }
                PromiseState::Pending => {}
            }
            let next = state.borrow_mut().queue.pop_front();
            let Some(call) = next else {
                return End::Fail(RunError::new(
                    "never_settles",
                    "The code awaits a promise that nothing will settle",
                    Some("only jnana.* and codemode.* calls settle by themselves; there are no timers or events"),
                ));
            };
            let args: Value = serde_json::from_str(&call.args).unwrap_or(Value::Null);
            let saved = (!call.saved.is_empty()).then_some(call.saved.as_str());
            let answer = match block_on(host.call_in(call.id, &call.tool, args, saved), ctl, &limits) {
                Ok(answer) => answer,
                Err(by) => {
                    return End::Stop(
                        by,
                        Some(StepRef {
                            step: call.id,
                            tool: call.tool,
                        }),
                    );
                }
            };
            let (ok, raw) = match answer {
                Ok(v) => (true, serde_json::to_string(&v).unwrap_or_else(|_| "null".into())),
                Err(e) => (false, serde_json::to_string(&e).unwrap_or_else(|_| "{}".into())),
            };
            ctl.code_start();
            let settled: rquickjs::Result<()> = settle.call((call.id, ok, raw));
            ctl.code_end();
            if let Err(e) = settled {
                return classify(&ctx, e, ctl, Stage::Run);
            }
        }
    }

    /// The hidden natives and the prelude; returns the prelude's settle function.
    fn install<'js>(&self, ctx: &Ctx<'js>, ctl: &Arc<Control>, state: &Rc<RefCell<State>>) -> rquickjs::Result<Function<'js>> {
        let natives = Object::new(ctx.clone())?;
        {
            let state = state.clone();
            let ctl = ctl.clone();
            let max_steps = self.limits.steps;
            natives.set(
                "enqueue",
                Function::new(ctx.clone(), move |tool: String, args: String, saved: rquickjs::function::Opt<String>| -> u32 {
                    let mut s = state.borrow_mut();
                    if s.steps >= max_steps {
                        // Not run: the run ends at the next interrupt check.
                        ctl.stop(StopBy::Limit(LimitKind::Steps));
                        return 0;
                    }
                    s.steps += 1;
                    let id = s.steps;
                    s.queue.push_back(Call { id, tool, args, saved: saved.0.unwrap_or_default() });
                    id
                })?,
            )?;
        }
        {
            let state = state.clone();
            natives.set(
                "log",
                Function::new(ctx.clone(), move |line: String| {
                    state.borrow_mut().logs.push(line);
                })?,
            )?;
        }
        {
            let api = self.api.clone();
            natives.set(
                "search",
                Function::new(ctx.clone(), move |query: String| -> String {
                    ok_json(&serde_json::json!({ "results": api.search(&query) }))
                })?,
            )?;
        }
        {
            let api = self.api.clone();
            natives.set(
                "describe",
                Function::new(ctx.clone(), move |path: String| -> String {
                    match api.describe(&path) {
                        Some(d) => ok_json(&Value::String(d)),
                        None => serde_json::json!({ "ok": false, "error": {
                            "code": "not_found",
                            "message": format!("Nothing is called {path:?} in the API"),
                            "hint": "find functions with codemode.search(words), then describe \"jnana.<name>\""
                        }})
                        .to_string(),
                    }
                })?,
            )?;
        }
        let globals = ctx.globals();
        globals.set("__jnana_natives", natives)?;
        let names = serde_json::to_string(&self.api.tool_names()).unwrap_or_else(|_| "[]".into());
        globals.set("__jnana_tools", ctx.json_parse(names)?)?;
        let mut options = EvalOptions::default();
        options.strict = false;
        options.filename = Some("prelude.js".into());
        ctx.eval_with_options(PRELUDE, options)
    }

    fn complete<'js>(&self, ctx: &Ctx<'js>, value: JsValue<'js>) -> End {
        match ctx.json_stringify(value) {
            Ok(Some(s)) => match s.to_string() {
                Ok(json) => {
                    let (result, note) = cap_result(json);
                    End::Done(result, note)
                }
                Err(e) => End::Fail(RunError::new("bad_result", format!("The result could not be read: {e}"), None)),
            },
            Ok(None) => End::Done(Value::Null, None),
            Err(rquickjs::Error::Exception) => {
                let thrown = ctx.catch();
                let message = describe_thrown(ctx, &thrown);
                End::Fail(RunError::new(
                    "bad_result",
                    format!("The result is not JSON: {message}"),
                    Some("return plain data: objects, arrays, strings, numbers, booleans, null (no BigInt, no cycles)"),
                ))
            }
            Err(e) => End::Fail(RunError::new("bad_result", format!("The result is not JSON: {e}"), None)),
        }
    }
}

/// A started run.
pub struct RunHandle {
    interrupt: Interrupt,
    rx: oneshot::Receiver<Finished>,
    thread: Option<JoinHandle<()>>,
}

impl RunHandle {
    /// The run's interrupt: stop it, or mark waits for the user.
    pub fn interrupt(&self) -> &Interrupt {
        &self.interrupt
    }

    pub fn stop(&self, by: StopBy) {
        self.interrupt.stop(by);
    }

    /// The outcome once the run has ended, without blocking.
    pub fn try_finished(&mut self) -> Option<Finished> {
        match self.rx.try_recv() {
            Ok(Some(f)) => Some(f),
            Ok(None) => None,
            Err(_) => Some(internal_failure("The code run's engine failed".into())),
        }
    }

    /// Await the outcome.
    pub async fn finished(self) -> Finished {
        let RunHandle { rx, thread, .. } = self;
        let finished = rx
            .await
            .unwrap_or_else(|_| internal_failure("The code run's engine failed".into()));
        drop(thread);
        finished
    }

    /// Block until the outcome.
    pub fn join(mut self) -> Finished {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.try_finished()
            .unwrap_or_else(|| internal_failure("The code run's engine failed".into()))
    }
}

#[derive(Default)]
struct State {
    queue: VecDeque<Call>,
    steps: u32,
    logs: Logs,
}

struct Call {
    id: u32,
    tool: String,
    args: String,
    /// The saved code (`codemode.run`) the call was made in; empty outside.
    saved: String,
}

#[derive(Default)]
struct Logs {
    lines: Vec<String>,
    bytes: usize,
    dropped: usize,
    forwarded: usize,
}

impl Logs {
    fn push(&mut self, line: String) {
        if self.bytes + line.len() > LOG_CAP_BYTES {
            self.dropped += 1;
            return;
        }
        self.bytes += line.len();
        self.lines.push(line);
    }

    fn forward(&mut self, host: &dyn Host) {
        for line in &self.lines[self.forwarded..] {
            host.log(line);
        }
        self.forwarded = self.lines.len();
    }

    fn finish(&mut self, host: &dyn Host) -> Vec<String> {
        self.forward(host);
        let mut lines = std::mem::take(&mut self.lines);
        if self.dropped > 0 {
            lines.push(format!("… {} more log lines not kept (logs are kept up to 100 KB)", self.dropped));
        }
        lines
    }
}

/// The run's allocator: Rust's, capped at the Memory limit. It counts what
/// it hands out and marks `refused` when an allocation would pass the cap.
struct Capped {
    limit: usize,
    used: usize,
    refused: Arc<AtomicBool>,
}

impl Capped {
    fn fits(&mut self, more: usize) -> bool {
        let fits = self.used.checked_add(more).is_some_and(|n| n <= self.limit);
        if !fits {
            self.refused.store(true, Ordering::Relaxed);
        }
        fits
    }
}

// SAFETY: every call goes to RustAllocator, which keeps the trait's
// contract; this only counts sizes and may return null (allowed).
unsafe impl Allocator for Capped {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        if size == 0 || !self.fits(size) {
            return std::ptr::null_mut();
        }
        let p = RustAllocator.alloc(size);
        if !p.is_null() {
            self.used += unsafe { RustAllocator::usable_size(p) };
        }
        p
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        let Some(total) = count.checked_mul(size) else { return std::ptr::null_mut() };
        if total == 0 || !self.fits(total) {
            return std::ptr::null_mut();
        }
        let p = RustAllocator.calloc(count, size);
        if !p.is_null() {
            self.used += unsafe { RustAllocator::usable_size(p) };
        }
        p
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8) {
        if ptr.is_null() {
            return;
        }
        self.used = self.used.saturating_sub(unsafe { RustAllocator::usable_size(ptr) });
        unsafe { RustAllocator.dealloc(ptr) }
    }

    unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize) -> *mut u8 {
        if ptr.is_null() {
            return self.alloc(new_size);
        }
        if new_size == 0 {
            unsafe { self.dealloc(ptr) };
            return std::ptr::null_mut();
        }
        let old = unsafe { RustAllocator::usable_size(ptr) };
        if new_size > old && !self.fits(new_size - old) {
            return std::ptr::null_mut();
        }
        let p = unsafe { RustAllocator.realloc(ptr, new_size) };
        if !p.is_null() {
            self.used = self.used.saturating_sub(old) + unsafe { RustAllocator::usable_size(p) };
        }
        p
    }

    unsafe fn usable_size(ptr: *mut u8) -> usize {
        unsafe { RustAllocator::usable_size(ptr) }
    }
}

enum End {
    Done(Value, Option<String>),
    Fail(RunError),
    Stop(StopBy, Option<StepRef>),
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Compile,
    Run,
}

fn classify<'js>(ctx: &Ctx<'js>, err: rquickjs::Error, ctl: &Control, stage: Stage) -> End {
    if let Some(by) = ctl.stopped() {
        return End::Stop(by, None);
    }
    match err {
        rquickjs::Error::Allocation => {
            ctl.stop(StopBy::Limit(LimitKind::Memory));
            End::Stop(StopBy::Limit(LimitKind::Memory), None)
        }
        rquickjs::Error::Exception => {
            let thrown = ctx.catch();
            from_thrown(ctx, thrown, ctl, stage)
        }
        other => End::Fail(RunError::new("code_error", other.to_string(), None)),
    }
}

fn from_thrown<'js>(ctx: &Ctx<'js>, thrown: JsValue<'js>, ctl: &Control, stage: Stage) -> End {
    if let Some(by) = ctl.stopped() {
        return End::Stop(by, None);
    }
    let Ok(obj) = thrown.get::<Object>() else {
        return End::Fail(RunError::new(
            "code_error",
            format!("Uncaught {}", describe_thrown(ctx, &thrown)),
            None,
        ));
    };
    let get = |key: &str| -> Option<String> {
        let v: JsValue = obj.get(key).ok()?;
        if v.is_string() { v.get::<String>().ok() } else { None }
    };
    let name = get("name");
    let message = get("message").unwrap_or_default();
    if message.contains("out of memory") {
        ctl.stop(StopBy::Limit(LimitKind::Memory));
        return End::Stop(StopBy::Limit(LimitKind::Memory), None);
    }
    let stack = get("stack").filter(|s| !s.trim().is_empty());
    if name.as_deref() == Some("JnanaError") {
        if let Some(code) = get("code") {
            let data = obj
                .get::<_, JsValue>("data")
                .ok()
                .filter(|v| !v.is_undefined())
                .and_then(|v| ctx.json_stringify(v).ok().flatten())
                .and_then(|s| s.to_string().ok())
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(Value::Null);
            return End::Fail(RunError {
                code,
                message,
                hint: get("hint"),
                data,
                stack,
            });
        }
    }
    let name = name.unwrap_or_else(|| "Error".into());
    let code = if stage == Stage::Compile && name == "SyntaxError" {
        "syntax_error"
    } else {
        "code_error"
    };
    End::Fail(RunError {
        code: code.into(),
        message: if message.is_empty() { name } else { format!("{name}: {message}") },
        hint: None,
        data: Value::Null,
        stack,
    })
}

fn describe_thrown<'js>(ctx: &Ctx<'js>, v: &JsValue<'js>) -> String {
    if v.is_string() {
        return v.get::<String>().unwrap_or_default();
    }
    if let Ok(obj) = v.get::<Object>() {
        let msg: Option<String> = obj.get("message").ok();
        if let Some(m) = msg {
            return m;
        }
    }
    ctx.json_stringify(v.clone())
        .ok()
        .flatten()
        .and_then(|s| s.to_string().ok())
        .unwrap_or_else(|| "a value".into())
}

fn ok_json(value: &Value) -> String {
    serde_json::json!({ "ok": true, "value": value }).to_string()
}

fn stopped(by: StopBy, limits: &Limits, during: Option<StepRef>, logs: Vec<String>) -> RunOutcome {
    let (message, hint) = match by {
        StopBy::Limit(kind) => (Some(kind.message(limits)), Some(kind.hint().to_string())),
        _ => (None, None),
    };
    RunOutcome::Stopped {
        by,
        message,
        hint,
        during,
        logs,
    }
}

fn internal_error(message: String) -> RunOutcome {
    RunOutcome::Error {
        error: RunError::new("internal", message, None),
        logs: Vec::new(),
    }
}

fn internal_failure(message: String) -> Finished {
    Finished {
        outcome: internal_error(message),
        steps: 0,
        code_time: Duration::ZERO,
        elapsed: Duration::ZERO,
    }
}

struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// Poll `fut` on this thread until it is ready, or until the run is stopped or
/// passes its whole-run limit (then the future is dropped).
fn block_on<F: Future>(fut: F, ctl: &Control, limits: &Limits) -> Result<F::Output, StopBy> {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = TaskContext::from_waker(&waker);
    let mut fut = pin!(fut);
    loop {
        if let Some(by) = ctl.check(limits) {
            return Err(by);
        }
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return Ok(v);
        }
        thread::park_timeout(Duration::from_millis(100));
    }
}

/// A TypeScript-only construct in `code`, if one is there (checked only when
/// the code doesn't parse as JavaScript).
pub(crate) fn typescript_marker(code: &str) -> Option<&'static str> {
    const MARKERS: &[&str] = &[
        ": string", ": number", ": boolean", ": any", ": unknown", ": void", ": never", ": Promise<",
        ": Record<", ": Array<", "interface ", " as const", " as any", " as string", " as number",
        " as unknown", "<T>", "readonly ", ": RunAnswer",
    ];
    if let Some(m) = MARKERS.iter().find(|m| code.contains(*m)) {
        return Some(m);
    }
    code.lines()
        .map(str::trim_start)
        .any(|l| l.starts_with("type ") && l.contains('='))
        .then_some("type … =")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typescript_is_spotted() {
        assert_eq!(typescript_marker("async (): Promise<number> => 1"), Some(": Promise<"));
        assert_eq!(typescript_marker("async () => { const n: number = 1 }"), Some(": number"));
        assert_eq!(typescript_marker("type A = { a: 1 };\nasync () => 1"), Some("type … ="));
        assert_eq!(typescript_marker("async () => ({ a: 1 })"), None);
    }
}
