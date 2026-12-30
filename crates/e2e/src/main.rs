//! `jnana-e2e`: starts the built debug app with a throwaway config folder and
//! HOME, drives it through its automation socket (docs/AUTOMATION.md) and
//! prints a table of scenario by database. This file reads the command line
//! and runs each database in turn.
//!
//! Not here: the databases (`databases.rs`), their SQL (`dialect.rs`), the
//! app process and its socket (`app.rs`), a scenario's steps and waits
//! (`ctx.rs`), the scenarios (`scenarios.rs`, `hangs.rs`), the numbers
//! (`speed.rs`), the first use (`first.rs`, `first_home.rs`), SSH
//! (`ssh.rs`), the table (`report.rs`), pictures of the window (`shots.rs`),
//! the stand-in server (`stand_in.rs`), a long silence with changes open
//! (`silence.rs`).
//!
//! ```text
//! cargo build -p jnana -p jnana-e2e
//! xvfb-run -a target/debug/jnana-e2e                 # postgres, mariadb, oracle
//! xvfb-run -a target/debug/jnana-e2e --db postgres --only connect,select
//! target/debug/jnana-e2e --def mysql84,mysql,127.0.0.1,3307,jnana,jnana,shop --db mysql84
//! xvfb-run -a target/debug/jnana-e2e --group hangs --db postgres \
//!     --freeze "docker pause pg" --wake "docker unpause pg"
//! xvfb-run -a target/debug/jnana-e2e --group speed --db postgres --tables 20000
//! xvfb-run -a target/debug/jnana-e2e --group ssh
//! ```

mod app;
mod ctx;
mod databases;
mod dialect;
mod first;
mod first_home;
mod hangs;
mod report;
mod scenarios;
mod shots;
mod silence;
mod speed;
mod ssh;
mod stand_in;

use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "usage: jnana-e2e [--db NAME]... [--def name,engine,host,port,user,password,database]... [--only scenario,...] [--shots state,...] [--group all|first|hangs|speed|ssh] [--freeze CMD --wake CMD] [--tables N] [--bin PATH] [--list]";

struct Args {
    databases: Vec<String>,
    defined: Vec<String>,
    only: Vec<String>,
    shots: Vec<String>,
    group: String,
    options: ctx::Options,
    /// Tables made for the speed group's panel.
    tables: usize,
    bin: PathBuf,
    list: bool,
}

fn args() -> anyhow::Result<Args> {
    let default_bin = std::env::var_os("JNANA_BIN").map_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/debug/jnana")), PathBuf::from);
    let mut out = Args { databases: Vec::new(), defined: Vec::new(), only: Vec::new(), shots: Vec::new(), group: "all".into(), options: ctx::Options::default(), tables: 20_000, bin: default_bin, list: false };
    let mut words = std::env::args().skip(1);
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or_else(|| anyhow::anyhow!("{word} needs a value\n{USAGE}"));
        match word.as_str() {
            "--db" => out.databases.push(value()?),
            "--def" => out.defined.push(value()?),
            "--only" => out.only.extend(value()?.split(',').map(str::to_string)),
            "--shots" => out.shots.extend(value()?.split(',').map(str::to_string)),
            "--group" => out.group = value()?,
            "--freeze" => out.options.freeze = Some(value()?),
            "--wake" => out.options.wake = Some(value()?),
            "--tables" => out.tables = value()?.parse()?,
            "--bin" => out.bin = PathBuf::from(value()?),
            "--list" => out.list = true,
            _ => anyhow::bail!("{word}: unknown\n{USAGE}"),
        }
    }
    Ok(out)
}

fn run() -> anyhow::Result<bool> {
    let args = args()?;
    let mut table = databases::defaults();
    let from_env = std::env::var("JNANA_E2E_DB").unwrap_or_default();
    for spec in from_env.split(';').filter(|s| !s.trim().is_empty()).chain(args.defined.iter().map(String::as_str)) {
        let db = databases::parse(spec)?;
        table.retain(|d| d.name != db.name);
        table.push(db);
    }
    let group: Vec<&scenarios::Scenario> = match args.group.as_str() {
        "all" => scenarios::all().collect(),
        "hangs" => hangs::SCENARIOS.iter().collect(),
        "speed" | "first" | "ssh" => Vec::new(),
        other => anyhow::bail!("no group {other}: all, first, hangs, speed or ssh"),
    };
    let speed = args.group == "speed";
    let first = args.group == "first";
    let ssh = args.group == "ssh";
    let cases = if first {
        first::names(&args.only)
    } else if ssh {
        ssh::names(&args.only)
    } else {
        Vec::new()
    };
    let scenarios: Vec<_> = group.into_iter().filter(|s| args.only.is_empty() || args.only.iter().any(|o| o == s.name)).collect();
    if args.list {
        for db in &table {
            println!("database {} ({} {}:{})", db.name, databases::engine_word(db.engine), db.host, db.port);
        }
        for s in &scenarios {
            println!("scenario {}", s.name);
        }
        for case in &cases {
            println!("case {case}");
        }
        println!("states for --shots: {}", shots::STATES.join(", "));
        return Ok(true);
    }
    anyhow::ensure!(args.bin.is_file(), "no app at {} (build it, or pass --bin)", args.bin.display());
    anyhow::ensure!(speed || !scenarios.is_empty() || !cases.is_empty(), "no scenario of those names; --list shows them");
    let chosen: Vec<_> = match args.databases.as_slice() {
        [] => table.iter().collect(),
        names => names
            .iter()
            .map(|n| table.iter().find(|d| &d.name == n).ok_or_else(|| anyhow::anyhow!("no database {n}; --list shows them")))
            .collect::<anyhow::Result<_>>()?,
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let rows = scenarios.iter().map(|s| s.name as &str).chain(cases.iter().map(String::as_str));
    let columns = first.then_some(first::HERE).into_iter().chain(chosen.iter().map(|d| d.name.as_str()));
    let mut report = report::Report::new(rows, columns);
    if let Some(unknown) = args.shots.iter().find(|s| !shots::STATES.contains(&s.as_str())) {
        anyhow::bail!("no state {unknown}; --list shows them");
    }
    let mut pictures = shots::Shots::new(args.shots.clone());
    if first {
        first::run(&runtime, &args.bin, &chosen, &args.only, &mut report);
        print!("{}", report.render());
        return Ok(!report.failed());
    }
    if ssh {
        ssh::run(&runtime, &args.bin, &chosen, &args.only, &mut report);
        print!("{}", report.render());
        return Ok(!report.failed());
    }
    for db in chosen {
        eprintln!("== {}", db.name);
        if speed {
            speed::run(&runtime, &args.bin, db, args.tables, &mut report);
        } else {
            ctx::run_database(&runtime, &args.bin, db, &scenarios, &args.options, &mut pictures, &mut report);
        }
    }
    print!("{}", report.render());
    Ok(!report.failed())
}

fn main() -> ExitCode {
    // A copy of this program started as a stand-in server does only that.
    let mut words = std::env::args().skip(1);
    if words.next().as_deref() == Some(stand_in::ARGUMENT) {
        let (port, log) = (words.next().and_then(|p| p.parse::<u16>().ok()), words.next().map(PathBuf::from));
        return match port.zip(log).map(|(port, log)| stand_in::serve(port, &log)) {
            Some(Ok(())) => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        };
    }
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("jnana-e2e: {e:#}");
            ExitCode::from(2)
        }
    }
}
