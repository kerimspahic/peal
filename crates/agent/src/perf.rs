//! Timings for the work every hook costs the agent. Ignored by default:
//! `cargo test --release -p peal-agent perf -- --ignored --nocapture --test-threads=1`

use std::fs::File;
use std::hint::black_box;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use peal_proto::{Envelope, Message};
use serde_json::{Value, json};

use super::*;

fn time<T>(label: &str, runs: u32, mut f: impl FnMut() -> T) -> Duration {
    black_box(f());
    let mut each: Vec<Duration> = (0..runs)
        .map(|_| {
            let t = Instant::now();
            black_box(f());
            t.elapsed()
        })
        .collect();
    each.sort();
    let median = each[each.len() / 2];
    println!(
        "{label:<52} median {:>10.3?}  min {:>10.3?}",
        median, each[0]
    );
    median
}

/// A transcript shaped like Claude Code's: a first prompt, then turns of a
/// reply and a tool result, the result carrying most of the bytes.
fn transcript(bytes: usize) -> PathBuf {
    let path = std::env::temp_dir().join(format!("peal-perf-{bytes}.jsonl"));
    if path.metadata().is_ok_and(|m| m.len() as usize >= bytes) {
        return path;
    }
    let mut out = std::io::BufWriter::new(File::create(&path).unwrap());
    let prompt = json!({"type":"user","isSidechain":false,"message":{"role":"user","content":"Make the panel faster"}});
    writeln!(out, "{prompt}").unwrap();
    let output = "drwxr-xr-x  12 user staff  384 Dec  6 15:45 target\n".repeat(80);
    let mut written = 0;
    let mut turn = 0u64;
    while written < bytes {
        let reply = json!({"type":"assistant","isSidechain":false,"message":{
            "model":"claude-opus-5-5","role":"assistant",
            "content":[{"type":"tool_use","id":format!("t{turn}"),"name":"Bash","input":{"command":"ls -la"}}],
            "usage":{"input_tokens":3,"cache_creation_input_tokens":1200,"cache_read_input_tokens":80000 + turn}}});
        let result = json!({"type":"user","isSidechain":false,"message":{"role":"user",
            "content":[{"type":"tool_result","tool_use_id":format!("t{turn}"),"content":output}]}});
        let lines = format!("{reply}\n{result}\n");
        out.write_all(lines.as_bytes()).unwrap();
        written += lines.len();
        turn += 1;
    }
    let title = json!({"type":"ai-title","aiTitle":"Make the panel faster"});
    writeln!(out, "{title}").unwrap();
    path
}

fn hook(event: &str, transcript: &Path, extra: Value) -> Message {
    let mut payload = json!({
        "session_id": "perf-1",
        "transcript_path": transcript,
        "cwd": "/Users/me/web",
        "hook_event_name": event,
        "tool_name": "Bash",
        "tool_input": {"command": "ls -la"},
    });
    if let (Some(fields), Some(extra)) = (payload.as_object_mut(), extra.as_object()) {
        fields.extend(extra.clone());
    }
    Message::Hook {
        payload,
        host: Some("com.microsoft.VSCode".into()),
        project_dir: Some("/Users/me/web".into()),
        entrypoint: Some("claude-vscode".into()),
    }
}

#[test]
#[ignore]
fn title_scan_grows_with_the_transcript() {
    for mb in [2, 9, 50, 150] {
        let path = transcript(mb << 20);
        let runs = if mb > 20 { 5 } else { 20 };
        let median = time(
            &format!("session_title, {mb} MB transcript, first look"),
            runs,
            || transcript::session_title(BufReader::new(File::open(&path).unwrap())),
        );
        println!("{:<52} {:>10.0} MB/s", "", mb as f64 / median.as_secs_f64());
        let path = path.to_str().unwrap();
        transcript::title_of(path);
        time(
            &format!("title_of, {mb} MB transcript, later look"),
            200,
            || transcript::title_of(path),
        );
    }
    // Synthetic lines are long and few; a real transcript is the check.
    if let Some(path) = std::env::var_os("PEAL_PERF_TRANSCRIPT") {
        let mb = Path::new(&path).metadata().unwrap().len() as f64 / (1 << 20) as f64;
        let median = time(
            &format!("session_title, real {mb:.0} MB transcript"),
            5,
            || transcript::session_title(BufReader::new(File::open(&path).unwrap())),
        );
        println!("{:<52} {:>10.0} MB/s", "", mb / median.as_secs_f64());
    }
}

#[test]
#[ignore]
fn latest_reply_reads_only_the_tail() {
    for mb in [2, 150] {
        let path = transcript(mb << 20);
        time(
            &format!("transcript::latest, {mb} MB transcript"),
            200,
            || transcript::latest(File::open(&path).unwrap()),
        );
    }
}

#[test]
#[ignore]
fn prepare_per_event() {
    let path = transcript(9 << 20);
    let cases = [
        ("PreToolUse", json!({})),
        ("PostToolUse", json!({"tool_response": {"stdout": "ok"}})),
        (
            "PermissionRequest (Bash pipeline)",
            json!({"hook_event_name": "PermissionRequest", "tool_input": {"command":
                "cd /Users/me/web && git diff --stat main...HEAD | grep -v lock | sort -rn | head -20 && rm -rf build/tmp && sudo env FOO=1 cargo test --release 2>&1 | tee /tmp/out.log"}}),
        ),
        (
            "PermissionRequest (Edit)",
            json!({"hook_event_name": "PermissionRequest", "tool_name": "Edit",
                "tool_input": {"file_path": "/Users/me/web/src/app.ts", "old_string": "a", "new_string": "b"}}),
        ),
    ];
    for (label, extra) in cases {
        let event = label.split(' ').next().unwrap();
        time(&format!("prepare {label}, 9 MB transcript"), 500, || {
            prepare(hook(event, &path, extra.clone()))
        });
    }
}

#[test]
#[ignore]
fn envelope_parse_on_the_socket_thread() {
    let path = transcript(2 << 20);
    let line = serde_json::to_string(&Envelope::new(hook("PreToolUse", &path, json!({})))).unwrap();
    time(
        &format!("parse one {} B hook line", line.len()),
        2000,
        || serde_json::from_str::<Envelope>(&line).unwrap(),
    );
}

#[test]
#[ignore]
fn guard_classify() {
    let cases = [
        ("Read", json!({"file_path": "/Users/me/web/a.rs"})),
        ("Bash", json!({"command": "ls -la"})),
        (
            "Bash",
            json!({"command": "cd /Users/me/web && git diff --stat main...HEAD | grep -v lock | sort -rn | head -20 && rm -rf build/tmp && sudo env FOO=1 cargo test --release 2>&1 | tee /tmp/out.log"}),
        ),
        (
            "Bash",
            json!({"command": format!("cat > /tmp/x.py <<'EOF'\n{}EOF\npython3 /tmp/x.py", "print('hello world')\n".repeat(400))}),
        ),
    ];
    for (tool, input) in cases {
        let label = input["command"]
            .as_str()
            .map(|c| format!("guard {tool} ({} chars)", c.len()))
            .unwrap_or(format!("guard {tool}"));
        time(&label, 2000, || {
            guard::classify(tool, &input, "/Users/me/web", "/Users/me")
        });
    }
}

/// What `refresh` does before it touches AppKit: prune, then build the
/// wings' and the panel's models from every session.
#[test]
#[ignore]
fn store_per_event_with_many_sessions() {
    for sessions in [1, 10, 50] {
        let mut store = store::Store::default();
        let now = Instant::now();
        for i in 0..sessions {
            let event = SessionEvent {
                id: format!("s{i}"),
                folder: format!("/Users/me/project-{i}"),
                ..Default::default()
            };
            store.apply(event, claude::Activity::Started, now);
        }
        let mut n = 0u64;
        time(
            &format!("apply + prune + models + panel view, {sessions} sessions"),
            2000,
            || {
                n += 1;
                let event = SessionEvent {
                    id: format!("s{}", n % sessions as u64),
                    folder: format!("/Users/me/project-{}", n % sessions as u64),
                    detail: Some("Bash: cargo test".into()),
                    ..Default::default()
                };
                store.apply(event, claude::Activity::Working, now);
                store.prune(now);
                let panel = store.panel(now);
                let view = panel_view::view(
                    &panel,
                    panel_view::Shown {
                        selected: Some("s0"),
                        ..Default::default()
                    },
                );
                (store.model(now), view)
            },
        );
    }
}
