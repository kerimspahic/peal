//! `peal run <command>`: runs it here as if typed alone, with the notch
//! showing it until it ends.

use std::ffi::{CStr, OsString, c_char, c_int};
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Instant;

use peal_proto::{CommandDone, CommandStarted, Message};

unsafe extern "C" {
    fn signal(number: c_int, handler: usize) -> usize;
    fn kill(pid: c_int, number: c_int) -> c_int;
    fn ttyname(fd: c_int) -> *const c_char;
}

const SIGINT: c_int = 2;
const SIGQUIT: c_int = 3;
const SIGTERM: c_int = 15;
const SIG_IGN: usize = 1;

static CHILD: AtomicI32 = AtomicI32::new(0);

/// The terminal sends ⌃C to the command too; what it does then is up to it.
extern "C" fn leave_it(_: c_int) {}

extern "C" fn pass_on(number: c_int) {
    let child = CHILD.load(Ordering::Relaxed);
    if child > 0 {
        // SAFETY: `kill` is safe to call from a signal handler.
        unsafe { kill(child, number) };
    }
}

/// A handler, not SIG_IGN, which the command would inherit. One already
/// ignored (under `nohup`, or in the background of a script) stays so.
fn handle(number: c_int, handler: extern "C" fn(c_int)) {
    // SAFETY: both handlers only do what a signal handler may.
    unsafe {
        if signal(number, handler as *const () as usize) == SIG_IGN {
            signal(number, SIG_IGN);
        }
    }
}

pub fn run(args: Vec<OsString>) -> ExitCode {
    let args = match args.split_first() {
        Some((dashes, rest)) if dashes == "--" => rest,
        _ => &args,
    };
    let Some((program, rest)) = args.split_first() else {
        eprintln!("peal: run what? peal run <command>");
        return ExitCode::from(2);
    };
    handle(SIGINT, leave_it);
    handle(SIGQUIT, leave_it);
    let started = Instant::now();
    let mut child = match Command::new(program).args(rest).spawn() {
        Ok(child) => child,
        Err(err) => {
            let missing = err.kind() == io::ErrorKind::NotFound;
            let program = program.to_string_lossy();
            if missing {
                eprintln!("peal: command not found: {program}");
            } else {
                eprintln!("peal: {program}: {err}");
            }
            // As a shell has it.
            return ExitCode::from(if missing { 127 } else { 126 });
        }
    };
    CHILD.store(child.id() as i32, Ordering::Relaxed);
    handle(SIGTERM, pass_on);

    let command = args
        .iter()
        .map(|arg| arg.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let what = CommandStarted {
        command,
        cwd: std::env::current_dir()
            .ok()
            .map(|dir| dir.to_string_lossy().into_owned()),
        tty: tty(),
        host: std::env::var("__CFBundleIdentifier").ok(),
    };
    // Without Peal the command runs all the same, and doesn't start it.
    let peal = crate::send_to_running(&Message::Run(what.clone())).ok();
    let status = child.wait();
    CHILD.store(0, Ordering::Relaxed);
    let code = match status {
        Ok(status) => status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal))
            .unwrap_or(1),
        Err(err) => {
            eprintln!("peal: {err}");
            1
        }
    };
    if let Some(peal) = peal {
        finish(peal, what, code, started);
    }
    ExitCode::from(code as u8)
}

fn finish(mut peal: UnixStream, what: CommandStarted, code: i32, started: Instant) {
    let done = Message::Command(CommandDone {
        command: what.command,
        code,
        seconds: started.elapsed().as_secs_f64(),
        cwd: what.cwd,
        tty: what.tty,
        host: what.host,
        watched: true,
    });
    let told = crate::line(&done).and_then(|line| peal.write_all(&line));
    // Peal restarted meanwhile, for an update say: the new one never heard
    // of it starting, but can still say how it ended.
    if told.is_err() {
        let _ = crate::send_to_running(&done);
    }
}

fn tty() -> Option<String> {
    (0..3).find_map(|fd| {
        // SAFETY: the name is copied before the next call overwrites it.
        let name = unsafe { ttyname(fd) };
        (!name.is_null()).then(|| {
            unsafe { CStr::from_ptr(name) }
                .to_string_lossy()
                .into_owned()
        })
    })
}
