mod install;

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::thread;
use std::time::Duration;

use peal_proto::{BUNDLE_ID, Envelope, Message, Notify, socket_path};

const USAGE: &str = "usage:
  peal notify --title <text> [--source <name>] [--subtitle <text>] [--body <text>]
  peal hook < hook.json
  peal install-hooks";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("notify") => match parse_notify(&args[1..]) {
            Ok(notify) => report(send(Message::Notify(notify))),
            Err(err) => {
                eprintln!("peal: {err}\n{USAGE}");
                ExitCode::from(2)
            }
        },
        // A hook must never fail or block the Claude Code session it runs in,
        // so every error is swallowed and Claude Code carries on as if Peal
        // weren't installed.
        Some("hook") => {
            let _ = read_hook().and_then(send);
            ExitCode::SUCCESS
        }
        Some("install-hooks") => report(install::run()),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn parse_notify(args: &[String]) -> Result<Notify, String> {
    let (mut source, mut title, mut subtitle, mut body) = (None, None, None, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--source" => &mut source,
            "--title" => &mut title,
            "--subtitle" => &mut subtitle,
            "--body" => &mut body,
            other => return Err(format!("unknown argument `{other}`")),
        };
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        *slot = Some(value.clone());
    }
    Ok(Notify {
        source: source.unwrap_or_else(|| "default".into()),
        title: title.ok_or("--title is required")?,
        subtitle,
        body,
    })
}

fn read_hook() -> io::Result<Message> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    Ok(Message::Hook {
        payload: serde_json::from_str(&input)?,
        host: std::env::var("__CFBundleIdentifier").ok(),
    })
}

fn send(message: Message) -> io::Result<()> {
    let path = socket_path().ok_or_else(|| io::Error::other("HOME is not set"))?;
    let mut line = serde_json::to_vec(&Envelope::new(message))?;
    line.push(b'\n');
    connect(&path)?.write_all(&line)
}

fn connect(path: &Path) -> io::Result<UnixStream> {
    if let Ok(stream) = UnixStream::connect(path) {
        return Ok(stream);
    }
    let launched = Command::new("/usr/bin/open")
        .args(["-g", "-j", "-b", BUNDLE_ID])
        .status()?;
    if !launched.success() {
        return Err(io::Error::other("Peal.app is not installed"));
    }
    for _ in 0..10 {
        thread::sleep(Duration::from_millis(100));
        if let Ok(stream) = UnixStream::connect(path) {
            return Ok(stream);
        }
    }
    UnixStream::connect(path)
}

fn report(result: io::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("peal: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn notify_defaults_the_source() {
        let notify = parse_notify(&args(&["--title", "Hi", "--body", "there"])).unwrap();
        assert_eq!(notify.source, "default");
        assert_eq!(notify.title, "Hi");
        assert_eq!(notify.body.as_deref(), Some("there"));
        assert_eq!(notify.subtitle, None);
    }

    #[test]
    fn notify_requires_a_title() {
        assert!(parse_notify(&args(&["--source", "x"])).is_err());
    }

    #[test]
    fn notify_rejects_a_flag_without_a_value() {
        assert!(parse_notify(&args(&["--title"])).is_err());
    }

    #[test]
    fn notify_rejects_unknown_flags() {
        assert!(parse_notify(&args(&["--title", "a", "--colour", "red"])).is_err());
    }
}
