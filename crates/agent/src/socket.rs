use std::fs;
use std::io::{self, BufRead, BufReader};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::Duration;

use dispatch2::DispatchQueue;
use peal_proto::{Envelope, Message, PROTOCOL_VERSION, socket_path};

/// Binds the socket and hands each message to `on_message` on the main queue.
pub fn listen(on_message: fn(Message)) -> io::Result<()> {
    let path = socket_path().ok_or_else(|| io::Error::other("HOME is not set"))?;
    if UnixStream::connect(&path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "another peal-agent is already running",
        ));
    }

    // Other users are kept out by the 0700 directory, not by checking peers.
    let dir = path.parent().expect("socket path has a parent directory");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    match fs::remove_file(&path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;

    thread::Builder::new()
        .name("socket".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                thread::spawn(move || read_one(stream, on_message));
            }
        })?;
    Ok(())
}

fn read_one(stream: UnixStream, on_message: fn(Message)) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut line = String::new();
    if let Err(err) = BufReader::new(stream).read_line(&mut line) {
        eprintln!("peal-agent: read failed: {err}");
        return;
    }
    // A second agent probing whether this one is alive connects and sends nothing.
    if line.is_empty() {
        return;
    }
    match serde_json::from_str::<Envelope>(&line) {
        Ok(envelope) if envelope.v == PROTOCOL_VERSION => {
            DispatchQueue::main().exec_async(move || on_message(envelope.message));
        }
        Ok(envelope) => eprintln!(
            "peal-agent: protocol v{} from the CLI, expected v{PROTOCOL_VERSION}",
            envelope.v
        ),
        Err(err) => eprintln!("peal-agent: unreadable message: {err}"),
    }
}
