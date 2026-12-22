use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread;
use std::time::Duration;

use peal_proto::{Decision, Envelope, Message, PROTOCOL_VERSION, Reply, socket_path};

/// Far past any real hook: the CLI drops `tool_response`, the only field
/// that grows with a tool's output. A line longer than this is refused
/// rather than read into memory.
const MAX_LINE: u64 = 16 * 1024 * 1024;

/// The connection a message arrived on. Dropping it closes the connection,
/// which a waiting CLI reads as "no answer".
pub struct Connection {
    stream: UnixStream,
    /// Read along with the first line, past its end.
    ahead: Vec<u8>,
}

impl Connection {
    pub fn answer(mut self, decision: Decision) {
        let Ok(mut line) = serde_json::to_vec(&Reply::new(decision)) else {
            return;
        };
        line.push(b'\n');
        let _ = self.stream.set_write_timeout(Some(Duration::from_secs(2)));
        if let Err(err) = self.stream.write_all(&line) {
            eprintln!("peal-agent: answer not delivered: {err}");
        }
    }

    /// The next message, however long it takes; `None` once the CLI has
    /// gone.
    pub fn next(&self) -> Option<Message> {
        self.stream.set_read_timeout(None).ok()?;
        let mut line = String::new();
        BufReader::new(self.ahead.as_slice().chain(&self.stream).take(MAX_LINE))
            .read_line(&mut line)
            .ok()?;
        let envelope: Envelope = serde_json::from_str(&line).ok()?;
        (envelope.v == PROTOCOL_VERSION).then_some(envelope.message)
    }

    /// Whether the CLI hung up. A hook never sends more than its one line, so
    /// anything readable is the end of the stream.
    pub fn closed(&self) -> bool {
        if self.stream.set_nonblocking(true).is_err() {
            return false;
        }
        let closed = match (&self.stream).read(&mut [0; 1]) {
            Ok(0) => true,
            Ok(_) => false,
            Err(err) => err.kind() != io::ErrorKind::WouldBlock,
        };
        let _ = self.stream.set_nonblocking(false);
        closed
    }
}

/// Binds the socket and hands each message to `on_message`, on the thread
/// that read it, along with its connection.
pub fn listen(on_message: fn(Message, Connection)) -> io::Result<()> {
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

fn read_one(stream: UnixStream, on_message: fn(Message, Connection)) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut line = String::new();
    let mut reader = BufReader::new((&stream).take(MAX_LINE));
    if let Err(err) = reader.read_line(&mut line) {
        eprintln!("peal-agent: read failed: {err}");
        return;
    }
    // A second agent probing whether this one is alive connects and sends nothing.
    if line.is_empty() {
        return;
    }
    if !line.ends_with('\n') && line.len() as u64 >= MAX_LINE {
        eprintln!("peal-agent: message over {MAX_LINE} bytes dropped");
        return;
    }
    match serde_json::from_str::<Envelope>(&line) {
        Ok(envelope) if envelope.v == PROTOCOL_VERSION => {
            let ahead = reader.buffer().to_vec();
            on_message(envelope.message, Connection { stream, ahead });
        }
        Ok(envelope) => eprintln!(
            "peal-agent: protocol v{} from the CLI, expected v{PROTOCOL_VERSION}",
            envelope.v
        ),
        Err(err) => eprintln!("peal-agent: unreadable message: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quick command's end can arrive with its start.
    #[test]
    fn a_second_message_is_read_however_it_arrives() {
        use peal_proto::{CommandDone, CommandStarted};
        let line = |message| serde_json::to_string(&Envelope::new(message)).unwrap() + "\n";
        let done = || {
            Message::Command(CommandDone {
                command: "true".into(),
                code: 0,
                seconds: 0.1,
                cwd: None,
                tty: None,
                host: None,
                watched: true,
            })
        };
        let start = line(Message::Run(CommandStarted {
            command: "true".into(),
            cwd: None,
            tty: None,
            host: None,
        }));
        static NEXT: std::sync::Mutex<Vec<Option<Message>>> = std::sync::Mutex::new(Vec::new());
        let keep = |_, connection: Connection| NEXT.lock().unwrap().push(connection.next());

        let (mut cli, agent) = UnixStream::pair().unwrap();
        cli.write_all((start.clone() + &line(done())).as_bytes())
            .unwrap();
        read_one(agent, keep);

        let (mut cli, agent) = UnixStream::pair().unwrap();
        cli.write_all(start.as_bytes()).unwrap();
        let later = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            cli.write_all(line(done()).as_bytes()).unwrap();
        });
        read_one(agent, keep);
        later.join().unwrap();

        let (mut cli, agent) = UnixStream::pair().unwrap();
        cli.write_all(start.as_bytes()).unwrap();
        drop(cli);
        read_one(agent, keep);
        assert_eq!(*NEXT.lock().unwrap(), [Some(done()), Some(done()), None]);
    }
}
