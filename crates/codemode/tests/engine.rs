//! Headless tests of the sandbox: limits, interrupt, what the code can't
//! reach, host errors, search/describe, the result cap.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt;
use jnana_codemode::{
    Api, Engine, Host, HostError, Interrupt, LimitKind, Limits, RunOutcome, StopBy, ToolSpec,
};
use serde_json::{json, Value};

#[derive(Default, Clone)]
struct MockHost {
    calls: Arc<Mutex<Vec<(u32, String, Value)>>>,
    logs: Arc<Mutex<Vec<String>>>,
    saved: Arc<Mutex<Vec<(String, String)>>>,
}

impl Host for MockHost {
    fn call(&self, step: u32, tool: &str, args: Value) -> LocalBoxFuture<'_, Result<Value, HostError>> {
        self.calls.lock().unwrap().push((step, tool.to_string(), args.clone()));
        match tool {
            "echo" => async move { Ok(args) }.boxed_local(),
            // Saved code: `codemode.run` answers the code its name was given
            // in `saved`; `codemode.save` answers like Jnana does.
            "codemode.save" => async { Ok(json!({"status": "saved"})) }.boxed_local(),
            "codemode.run" => {
                let name = args["name"].as_str().unwrap_or_default().to_string();
                let code = self.saved.lock().unwrap().iter().find(|(n, _)| *n == name).map(|(_, c)| c.clone());
                async move {
                    match code {
                        Some(code) => Ok(json!({"name": name, "code": code})),
                        None => Err(HostError::new("no_file", "not saved")),
                    }
                }
                .boxed_local()
            }
            "fail" => async {
                Err(HostError::new("connection_busy", "RaviBot holds shop-dev")
                    .hint("wait, or use another connection")
                    .data(json!({"holder": "RaviBot"})))
            }
            .boxed_local(),
            "sleep" => {
                let ms = args.get("ms").and_then(Value::as_u64).unwrap_or(100);
                let (tx, rx) = oneshot::channel();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(ms));
                    let _ = tx.send(());
                });
                async move {
                    let _ = rx.await;
                    Ok(json!({"slept": ms}))
                }
                .boxed_local()
            }
            // Never answers: a step waiting for the user.
            "forever" => futures::future::pending().boxed_local(),
            _ => async { Err(HostError::new("unknown_tool", "no such tool")) }.boxed_local(),
        }
    }

    fn log(&self, line: &str) {
        self.logs.lock().unwrap().push(line.to_string());
    }
}

fn api() -> Api {
    let obj = json!({"type": "object"});
    Api::new(vec![
        ToolSpec::new("echo", "Answer the arguments back.", obj.clone()),
        ToolSpec::new("fail", "Always answers an error.", obj.clone()),
        ToolSpec::new("sleep", "Wait a while, like a slow statement.", obj.clone()),
        ToolSpec::new("forever", "Never answers, like a card the user hasn't answered.", obj),
    ])
}

fn run_with(code: &str, limits: Limits) -> (jnana_codemode::Finished, MockHost) {
    let host = MockHost::default();
    let engine = Engine::new(api(), limits);
    let finished = engine.run_blocking(code, &host, &Interrupt::new());
    (finished, host)
}

fn run(code: &str) -> (jnana_codemode::Finished, MockHost) {
    run_with(code, Limits::default())
}

fn error_code(o: &RunOutcome) -> String {
    match o {
        RunOutcome::Error { error, .. } => error.code.clone(),
        other => panic!("expected an error, got {other:?}"),
    }
}

/// Oracle names columns in capitals: a row answers to the small letters
/// too, but shows each column once, and a column spelled small keeps its own.
#[test]
fn a_rows_columns_answer_to_small_letters() {
    let (f, _) = run(
        r#"async () => {
            const a = await jnana.echo({ blocks: [{ columns: ["ID", "Name", "name"], rows: [{ ID: 7, Name: "a", name: "b" }], rows_truncated: false }] });
            const row = a.blocks[0].rows[0];
            const other = await jnana.echo({ columns: ["ID"], rows: [{ ID: 1 }] });
            return { id: row.id, name: row.name, keys: Object.keys(row), json: JSON.stringify(row), untyped: other.rows[0].id === undefined };
        }"#,
    );
    match &f.outcome {
        RunOutcome::Completed { result, .. } => assert_eq!(
            result,
            &json!({ "id": 7, "name": "b", "keys": ["ID", "Name", "name"], "json": r#"{"ID":7,"Name":"a","name":"b"}"#, "untyped": true })
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn completes_with_result_logs_and_steps() {
    let (f, host) = run(
        r#"async () => {
            const a = await jnana.echo({ n: 1 });
            const b = await jnana.echo({ n: 2 });
            console.log("sum", a.n + b.n, { ok: true });
            return { sum: a.n + b.n };
        }"#,
    );
    match &f.outcome {
        RunOutcome::Completed { result, logs, result_note } => {
            assert_eq!(result, &json!({"sum": 3}));
            assert_eq!(logs, &vec![r#"sum 3 {"ok":true}"#.to_string()]);
            assert!(result_note.is_none());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(f.steps, 2);
    let calls = host.calls.lock().unwrap();
    assert_eq!(calls[0], (1, "echo".into(), json!({"n": 1})));
    assert_eq!(calls[1].0, 2);
    assert_eq!(host.logs.lock().unwrap().len(), 1);
}

#[test]
fn undefined_result_is_null_and_sync_functions_work() {
    let (f, _) = run("async () => { }");
    assert!(matches!(f.outcome, RunOutcome::Completed { result: Value::Null, .. }));
    let (f, _) = run("() => 41 + 1;");
    assert!(matches!(f.outcome, RunOutcome::Completed { result, .. } if result == json!(42)));
}

#[test]
fn host_error_thrown_uncaught_keeps_code_message_hint() {
    let (f, _) = run("async () => { await jnana.fail({}); return 1; }");
    match f.outcome {
        RunOutcome::Error { error, .. } => {
            assert_eq!(error.code, "connection_busy");
            assert_eq!(error.message, "RaviBot holds shop-dev");
            assert_eq!(error.hint.as_deref(), Some("wait, or use another connection"));
            assert_eq!(error.data, json!({"holder": "RaviBot"}));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn host_error_can_be_caught() {
    let (f, _) = run(
        r#"async () => {
            try { await jnana.fail({}); }
            catch (e) { return [e instanceof JnanaError, e.name, e.code, e.hint, e.data.holder]; }
        }"#,
    );
    match f.outcome {
        RunOutcome::Completed { result, .. } => assert_eq!(
            result,
            json!([true, "JnanaError", "connection_busy", "wait, or use another connection", "RaviBot"])
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn ordinary_exceptions_are_code_errors() {
    let (f, _) = run("async () => { null.x; }");
    assert_eq!(error_code(&f.outcome), "code_error");
    if let RunOutcome::Error { error, .. } = f.outcome {
        assert!(error.message.starts_with("TypeError"), "{}", error.message);
    }
    let (f, _) = run("async () => { throw 'nope'; }");
    assert_eq!(error_code(&f.outcome), "code_error");
}

#[test]
fn no_network_files_timers_or_modules() {
    let (f, _) = run(
        r#"async () => [typeof fetch, typeof require, typeof setTimeout, typeof setInterval,
            typeof XMLHttpRequest, typeof process, typeof std, typeof os, typeof __jnana_natives,
            typeof __jnana_tools]"#,
    );
    match f.outcome {
        RunOutcome::Completed { result, .. } => assert_eq!(result, Value::Array(vec![json!("undefined"); 10])),
        other => panic!("{other:?}"),
    }
    let (f, _) = run("async () => { await import('os'); }");
    assert!(matches!(f.outcome, RunOutcome::Error { .. }), "{:?}", f.outcome);
}

#[test]
fn typescript_is_rejected_as_plain_javascript_only() {
    let (f, _) = run("async (): Promise<number> => { const n: number = 1; return n; }");
    match f.outcome {
        RunOutcome::Error { error, .. } => {
            assert_eq!(error.code, "bad_code");
            assert!(error.message.contains("plain JavaScript only"), "{}", error.message);
        }
        other => panic!("{other:?}"),
    }
    let (f, _) = run("async () => { return ( }");
    assert_eq!(error_code(&f.outcome), "syntax_error");
    let (f, _) = run("42");
    assert_eq!(error_code(&f.outcome), "bad_code");
}

#[test]
fn awaiting_nothing_is_an_error_not_a_hang() {
    let (f, _) = run("async () => { await new Promise(() => {}); }");
    assert_eq!(error_code(&f.outcome), "never_settles");
}

#[test]
fn code_time_limit_stops_a_busy_loop() {
    let limits = Limits {
        code_time: Duration::from_millis(200),
        ..Limits::default()
    };
    let (f, _) = run_with("async () => { while (true) {} }", limits);
    match f.outcome {
        RunOutcome::Stopped { by, message, .. } => {
            assert_eq!(by, StopBy::Limit(LimitKind::CodeTime));
            assert!(message.unwrap().contains("Code time"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_busy_loop_cannot_catch_the_interrupt() {
    let limits = Limits {
        code_time: Duration::from_millis(200),
        ..Limits::default()
    };
    let (f, _) = run_with(
        "async () => { for (;;) { try { while (true) {} } catch (e) { } } }",
        limits,
    );
    assert_eq!(f.outcome.stopped_by(), Some(StopBy::Limit(LimitKind::CodeTime)));
}

#[test]
fn awaited_host_calls_do_not_count_as_code_time() {
    let limits = Limits {
        code_time: Duration::from_millis(250),
        ..Limits::default()
    };
    let (f, _) = run_with(
        "async () => { await jnana.sleep({ ms: 300 }); await jnana.sleep({ ms: 300 }); return 'done'; }",
        limits,
    );
    assert!(matches!(f.outcome, RunOutcome::Completed { .. }), "{:?}", f.outcome);
    assert!(f.code_time < Duration::from_millis(250));
    assert!(f.elapsed >= Duration::from_millis(600));
}

#[test]
fn whole_run_limit_ends_a_long_wait() {
    let limits = Limits {
        whole_run: Duration::from_millis(300),
        ..Limits::default()
    };
    let (f, _) = run_with("async () => { await jnana.sleep({ ms: 5000 }); }", limits);
    match f.outcome {
        RunOutcome::Stopped { by, during, .. } => {
            assert_eq!(by, StopBy::Limit(LimitKind::WholeRun));
            assert_eq!(during.unwrap().tool, "sleep");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn memory_limit_stops_the_run() {
    let limits = Limits {
        memory_bytes: 16 * 1024 * 1024,
        ..Limits::default()
    };
    let (f, _) = run_with(
        "async () => { const a = []; for (;;) a.push('x'.repeat(1024) + a.length); }",
        limits,
    );
    assert_eq!(f.outcome.stopped_by(), Some(StopBy::Limit(LimitKind::Memory)), "{:?}", f.outcome);
}

#[test]
fn steps_limit_stops_before_the_extra_call_runs() {
    let limits = Limits {
        steps: 3,
        ..Limits::default()
    };
    let (f, host) = run_with(
        "async () => { for (let i = 0; i < 10; i++) await jnana.echo({ i }); return 'all'; }",
        limits,
    );
    assert_eq!(f.outcome.stopped_by(), Some(StopBy::Limit(LimitKind::Steps)), "{:?}", f.outcome);
    assert_eq!(f.steps, 3);
    assert_eq!(host.calls.lock().unwrap().len(), 3);
}

#[test]
fn interrupt_stops_a_busy_loop_from_another_thread() {
    let engine = Engine::new(api(), Limits::default());
    let handle = engine.start("async () => { while (true) {} }".into(), Box::new(MockHost::default()));
    std::thread::sleep(Duration::from_millis(100));
    handle.stop(StopBy::User);
    let f = handle.join();
    assert_eq!(f.outcome.stopped_by(), Some(StopBy::User));
}

#[test]
fn interrupt_cancels_a_waiting_step() {
    let engine = Engine::new(api(), Limits::default());
    let handle = engine.start(
        "async () => { await jnana.echo({}); await jnana.forever({}); return 'never'; }".into(),
        Box::new(MockHost::default()),
    );
    std::thread::sleep(Duration::from_millis(100));
    handle.interrupt().stop(StopBy::Agent);
    let f = handle.join();
    match f.outcome {
        RunOutcome::Stopped { by, during, .. } => {
            assert_eq!(by, StopBy::Agent);
            let during = during.unwrap();
            assert_eq!((during.step, during.tool.as_str()), (2, "forever"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(f.steps, 2);
}

#[test]
fn waits_for_the_user_do_not_count_toward_whole_run() {
    let limits = Limits {
        whole_run: Duration::from_millis(200),
        ..Limits::default()
    };
    let engine = Engine::new(api(), limits);
    let handle = engine.start("async () => jnana.sleep({ ms: 500 })".into(), Box::new(MockHost::default()));
    handle.interrupt().set_waiting_for_user(true);
    let f = handle.join();
    assert!(matches!(f.outcome, RunOutcome::Completed { .. }), "{:?}", f.outcome);
}

#[test]
fn search_and_describe_from_code() {
    let (f, _) = run(
        r#"async () => {
            const s = await codemode.search("slow statement");
            const d = await codemode.describe("jnana.sleep");
            let missing;
            try { await codemode.describe("jnana.nope"); } catch (e) { missing = e.code; }
            return { first: s[0].path, d, missing };
        }"#,
    );
    match f.outcome {
        RunOutcome::Completed { result, .. } => {
            assert_eq!(result["first"], "jnana.sleep");
            assert!(result["d"].as_str().unwrap().contains("sleep(a?: Record<string, any>): Promise<any>;"));
            assert_eq!(result["missing"], "not_found");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn results_over_100_kb_are_cut_with_a_note() {
    let (f, _) = run("async () => 'x'.repeat(300 * 1024)");
    match f.outcome {
        RunOutcome::Completed { result, result_note, .. } => {
            assert!(result.as_str().unwrap().len() <= 100 * 1024);
            assert!(result_note.unwrap().contains("first 100 KB"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn results_that_are_not_json_say_so() {
    let (f, _) = run("async () => { const a = {}; a.a = a; return a; }");
    assert_eq!(error_code(&f.outcome), "bad_result");
}

#[test]
fn jnana_api_is_frozen_and_only_has_the_tools() {
    let (f, _) = run(
        r#"async () => { jnana.echo = null; return [Object.keys(jnana), typeof jnana.echo, Object.isFrozen(jnana)]; }"#,
    );
    match f.outcome {
        RunOutcome::Completed { result, .. } => {
            assert_eq!(result, json!([["echo", "fail", "sleep", "forever"], "function", true]))
        }
        other => panic!("{other:?}"),
    }
}

fn run_with_saved(code: &str, saved: &[(&str, &str)]) -> (jnana_codemode::Finished, MockHost) {
    let host = MockHost::default();
    *host.saved.lock().unwrap() = saved.iter().map(|(n, c)| (n.to_string(), c.to_string())).collect();
    let finished = Engine::new(api(), Limits::default()).run_blocking(code, &host, &Interrupt::new());
    (finished, host)
}

/// Tester report: save sent only the description, so the host stored the
/// run's own source. The `code` argument now goes to the host as given.
#[test]
fn codemode_save_sends_the_code_it_was_given() {
    let (f, host) = run(
        r#"async () => {
            await codemode.save("row count", { code: "async () => 7", description: "counts" });
            await codemode.save("no code", { description: "x" });
        }"#,
    );
    assert!(matches!(f.outcome, RunOutcome::Completed { .. }), "{:?}", f.outcome);
    let calls = host.calls.lock().unwrap();
    assert_eq!(calls[0].2, json!({"name": "row count", "code": "async () => 7", "description": "counts"}));
    assert!(calls[1].2.get("code").is_none(), "a missing code is not replaced by anything: {}", calls[1].2);
}

/// Saved code that runs its own name, or a cycle, stops with an error
/// naming the chain, and runs nothing more.
#[test]
fn saved_code_running_a_name_on_its_chain_is_refused() {
    let own = r#"async () => { return await codemode.run("loop"); }"#;
    let (f, host) = run_with_saved(r#"async () => await codemode.run("loop")"#, &[("loop", own)]);
    match &f.outcome {
        RunOutcome::Error { error, .. } => {
            assert_eq!(error.code, "recursion");
            assert!(error.message.contains(r#""loop" -> "loop""#) && error.message.contains("Nothing was run"), "{}", error.message);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(host.calls.lock().unwrap().len(), 1, "the second run never reached the host");

    let (a, b) = (r#"async () => await codemode.run("b")"#, r#"async () => await codemode.run("a")"#);
    let (f, _) = run_with_saved(r#"async () => await codemode.run("a")"#, &[("a", a), ("b", b)]);
    match &f.outcome {
        RunOutcome::Error { error, .. } => {
            assert_eq!(error.code, "recursion");
            assert!(error.message.contains(r#""a" -> "b" -> "a""#), "{}", error.message);
        }
        other => panic!("{other:?}"),
    }

    // The same name run twice in a row (not nested) is fine.
    let (f, _) = run_with_saved(r#"async () => [await codemode.run("one"), await codemode.run("one")]"#, &[("one", "async () => 1")]);
    assert!(matches!(f.outcome, RunOutcome::Completed { result, .. } if result == json!([1, 1])));
}
