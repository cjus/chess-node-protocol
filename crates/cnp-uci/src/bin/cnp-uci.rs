//! `cnp-uci`: a UCI engine as a CNP node, over standard input and output.
//!
//! ```text
//! cnp-uci [--option NAME=VALUE]... -- <engine program> [args...]
//! ```
//!
//! It starts the engine, sets the options given, and serves the client on its own standard input
//! and output (spec, 3.1), exiting as a node does (5.3): 0 after `shutdown`, 1 otherwise. The
//! engine's own complaints go to standard error.

use std::io::{self, BufReader};
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use cnp_uci::{Ended, Engine};

const USAGE: &str = "usage: cnp-uci [--option NAME=VALUE]... -- <engine program> [args...]";
/// How long an engine may take to say who it is, and to be ready after its options are set.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long an engine may take to quit before it is killed.
const QUIT_PATIENCE: Duration = Duration::from_millis(500);
/// How often to look whether it has.
const QUIT_CHECK: Duration = Duration::from_millis(10);

fn main() -> ExitCode {
    match run() {
        Ok(Ended::Client {
            after_shutdown: true,
        }) => ExitCode::SUCCESS,
        Ok(Ended::Client { .. }) => ExitCode::FAILURE,
        Ok(Ended::EngineGone) => failed("the engine ended"),
        Ok(Ended::EngineStuck) => failed("the engine didn't stop when told to"),
        Err(e) => failed(&e),
    }
}

fn failed(why: &str) -> ExitCode {
    eprintln!("cnp-uci: {why}");
    ExitCode::FAILURE
}

fn run() -> Result<Ended, String> {
    let mut args = std::env::args().skip(1);
    let mut options = Vec::new();
    loop {
        match args.next().as_deref() {
            Some("--") => break,
            Some("--option") => {
                let option = args.next().ok_or(USAGE)?;
                let (name, value) = option.split_once('=').ok_or(USAGE)?;
                options.push((name.to_string(), value.to_string()));
            }
            _ => return Err(USAGE.to_string()),
        }
    }
    let program = args.next().ok_or(USAGE)?;
    let child = Command::new(&program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program} wouldn't start: {e}"))?;
    let mut child = Owned(child);
    let (Some(input), Some(output)) = (child.0.stdin.take(), child.0.stdout.take()) else {
        return Err(format!("{program} has no standard input and output"));
    };
    let said = |e: cnp_uci::NotAnEngine| format!("{program}: {e}");
    let mut engine = Engine::greet(input, output, PATIENCE).map_err(said)?;
    for (name, value) in &options {
        engine.set(name, value).map_err(|e| e.to_string())?;
    }
    engine.ready(PATIENCE).map_err(said)?;
    Ok(engine.serve(BufReader::new(io::stdin()), io::stdout()))
}

/// The engine's process, ended when this is dropped: it has been told to quit, and is killed if it
/// doesn't. An engine left alone may go on for good.
struct Owned(Child);

impl Drop for Owned {
    fn drop(&mut self) {
        let deadline = Instant::now() + QUIT_PATIENCE;
        while Instant::now() < deadline {
            if matches!(self.0.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(QUIT_CHECK);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
