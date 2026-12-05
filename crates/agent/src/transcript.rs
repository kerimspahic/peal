//! What a session's transcript says that its hooks don't: the name Claude
//! Code shows for it, and the model answering it.

use std::io::{BufRead, Read, Seek, SeekFrom};

use serde_json::Value;

const MAX_CHARS: usize = 48;

/// A title the user set wins over the generated one; an untitled session falls
/// back to its first real prompt, which at least stays stable all session.
/// Read a line at a time: transcripts run to tens of megabytes.
pub fn session_title(transcript: impl BufRead) -> Option<String> {
    let mut custom = None;
    let mut generated = None;
    let mut first_prompt = None;
    for line in transcript.split(b'\n') {
        let Ok(line) = line else { break };
        let Ok(line) = std::str::from_utf8(&line) else {
            continue;
        };
        // Substring checks first: parsing every line of a long transcript as
        // JSON is the expensive part.
        if line.contains(r#""type":"custom-title""#) {
            custom = parse(line)
                .and_then(|v| string(&v["customTitle"]))
                .or(custom);
        } else if line.contains(r#""type":"ai-title""#) {
            generated = parse(line)
                .and_then(|v| string(&v["aiTitle"]))
                .or(generated);
        } else if first_prompt.is_none() && line.contains(r#""type":"user""#) {
            first_prompt = parse(line).as_ref().and_then(prompt_text);
        }
    }
    custom.or(generated).or(first_prompt).map(|t| truncate(&t))
}

/// The model is on every reply, so only the end of the file is read: this
/// runs on every tool call. A tail that holds no reply (one huge tool
/// result) gives `None`, and the caller keeps the model it had.
const TAIL: u64 = 64 * 1024;

/// The main agent's latest reply: the model behind it, so it follows
/// `/model`, and how much of the context it carried.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub model: String,
    /// Tokens the request held: fresh input plus what came from and went
    /// into the cache. `None` when the reply has no usage.
    pub context: Option<u64>,
}

/// The model behind the latest reply of the main agent.
#[cfg(test)]
pub fn model(transcript: impl Read + Seek) -> Option<String> {
    latest(transcript).map(|reply| reply.model)
}

/// The main agent's latest real reply. Subagents' replies (sidechains) can
/// use another model and another context.
pub fn latest(mut transcript: impl Read + Seek) -> Option<Reply> {
    let len = transcript.seek(SeekFrom::End(0)).ok()?;
    let start = len.saturating_sub(TAIL);
    transcript.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::new();
    transcript.read_to_end(&mut tail).ok()?;
    let mut lines = tail.split(|&b| b == b'\n');
    if start > 0 {
        // Starts mid-line.
        lines.next();
    }
    lines
        .rev()
        .filter_map(|line| std::str::from_utf8(line).ok())
        .filter(|line| line.contains(r#""type":"assistant""#))
        .filter_map(parse)
        .filter(|entry| entry["isSidechain"] != true)
        .find_map(|entry| {
            let message = &entry["message"];
            let model = string(&message["model"])
                // Claude Code's own messages, such as an API error, say
                // `<synthetic>`.
                .filter(|model| !model.starts_with('<'))?;
            let usage = &message["usage"];
            let context = usage["input_tokens"].as_u64().map(|input| {
                input
                    + usage["cache_creation_input_tokens"].as_u64().unwrap_or(0)
                    + usage["cache_read_input_tokens"].as_u64().unwrap_or(0)
            });
            Some(Reply { model, context })
        })
}

fn parse(line: &str) -> Option<Value> {
    serde_json::from_str(line).ok()
}

fn string(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// Subagent turns (sidechains) and harness bookkeeping (meta) aren't prompts;
/// tool results carry no text blocks; markup like `<command-name>` is noise.
fn prompt_text(entry: &Value) -> Option<String> {
    if entry["type"] != "user" || entry["isSidechain"] == true || entry["isMeta"] == true {
        return None;
    }
    let content = &entry["message"]["content"];
    let raw = match content.as_str() {
        Some(text) => text.to_string(),
        None => content
            .as_array()?
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join(" "),
    };
    let text = collapse_whitespace(&strip_markup(&raw));
    (!text.is_empty()).then_some(text)
}

/// Only Claude Code's own markup, whose tag names all have a hyphen
/// (`<command-name>`, `</local-command-stdout>`). What the user typed stays,
/// whether "a < b", `Vec<u8>` or `<div>`.
fn strip_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tag = &rest[start..];
        let end = tag.find('>').filter(|&end| is_tag_name(&tag[1..end]));
        let Some(end) = end else {
            out.push('<');
            rest = &tag[1..];
            continue;
        };
        let name = &tag[1..end];
        rest = if name == "system-reminder" {
            // Reminders are injected context, not what the user typed.
            match tag.find("</system-reminder>") {
                Some(close) => &tag[close + "</system-reminder>".len()..],
                None => "",
            }
        } else {
            out.push(' ');
            &tag[end + 1..]
        };
    }
    out.push_str(rest);
    out
}

fn is_tag_name(name: &str) -> bool {
    let name = name.strip_prefix('/').unwrap_or(name);
    name.contains('-')
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_CHARS {
        return text.to_string();
    }
    let kept: String = text.chars().take(MAX_CHARS - 1).collect();
    format!("{}…", kept.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript(lines: &[&str]) -> String {
        lines.join("\n")
    }

    const PROMPT: &str = r#"{"type":"user","isSidechain":false,"message":{"role":"user","content":"Tidy my zsh config"}}"#;
    const AI_OLD: &str = r#"{"type":"ai-title","aiTitle":"Zsh cleanup","sessionId":"s"}"#;
    const AI_NEW: &str = r#"{"type":"ai-title","aiTitle":"Tidy zsh config","sessionId":"s"}"#;
    const CUSTOM: &str = r#"{"type":"custom-title","customTitle":"dotfiles pass","sessionId":"s"}"#;

    #[test]
    fn custom_title_wins_and_the_latest_one_counts() {
        let later =
            r#"{"type":"custom-title","customTitle":"dotfiles, round two","sessionId":"s"}"#;
        let t = transcript(&[PROMPT, AI_NEW, CUSTOM, later]);
        assert_eq!(
            session_title(t.as_bytes()).as_deref(),
            Some("dotfiles, round two")
        );
    }

    #[test]
    fn generated_title_beats_the_first_prompt() {
        let t = transcript(&[PROMPT, AI_OLD, AI_NEW]);
        assert_eq!(
            session_title(t.as_bytes()).as_deref(),
            Some("Tidy zsh config")
        );
    }

    #[test]
    fn first_real_prompt_is_the_fallback() {
        let sidechain =
            r#"{"type":"user","isSidechain":true,"message":{"content":"subagent task"}}"#;
        let meta = r#"{"type":"user","isMeta":true,"message":{"content":"caveat"}}"#;
        let blocks = r#"{"type":"user","message":{"content":[{"type":"text","text":"<system-reminder>ctx</system-reminder>"},{"type":"text","text":"  Fix the\nflaky test "}]}}"#;
        let t = transcript(&[sidechain, meta, blocks, PROMPT]);
        assert_eq!(
            session_title(t.as_bytes()).as_deref(),
            Some("Fix the flaky test")
        );
    }

    #[test]
    fn command_markup_is_stripped_but_its_text_kept() {
        let cmd = r#"{"type":"user","message":{"content":"<command-name>/review</command-name>"}}"#;
        assert_eq!(session_title(cmd.as_bytes()).as_deref(), Some("/review"));
    }

    #[test]
    fn angle_brackets_in_prose_are_kept() {
        let prose = r#"{"type":"user","message":{"content":"Why is a < b true but c > d false"}}"#;
        assert_eq!(
            session_title(prose.as_bytes()).as_deref(),
            Some("Why is a < b true but c > d false")
        );
        let code = r#"{"type":"user","message":{"content":"Use Vec<u8> in <div>"}}"#;
        assert_eq!(
            session_title(code.as_bytes()).as_deref(),
            Some("Use Vec<u8> in <div>")
        );
    }

    #[test]
    fn a_line_that_is_not_utf8_is_skipped() {
        let mut bytes = b"\xff\xfe\n".to_vec();
        bytes.extend_from_slice(PROMPT.as_bytes());
        assert_eq!(
            session_title(&bytes[..]).as_deref(),
            Some("Tidy my zsh config")
        );
    }

    fn reply(model: &str, sidechain: bool) -> String {
        format!(
            r#"{{"type":"assistant","isSidechain":{sidechain},"message":{{"model":"{model}","content":[]}}}}"#
        )
    }

    #[test]
    fn model_is_the_main_agents_latest_real_reply() {
        let t = transcript(&[
            &reply("claude-sonnet-5-5", false),
            PROMPT,
            &reply("claude-opus-5-5", false),
            &reply("claude-haiku-5-5", true),
            &reply("<synthetic>", false),
            "",
        ]);
        assert_eq!(
            model(std::io::Cursor::new(t)).as_deref(),
            Some("claude-opus-5-5")
        );
    }

    #[test]
    fn model_reads_only_the_tail_and_skips_the_line_it_starts_in() {
        let padding = format!(
            r#"{{"type":"user","message":{{"content":"{}"}}}}"#,
            "x".repeat(TAIL as usize)
        );
        let t = transcript(&[&reply("claude-sonnet-5-5", false), &padding]);
        assert_eq!(model(std::io::Cursor::new(t)), None);
        let t = transcript(&[&padding, &reply("claude-opus-5-5", false)]);
        assert_eq!(
            model(std::io::Cursor::new(t)).as_deref(),
            Some("claude-opus-5-5")
        );
        assert_eq!(model(std::io::Cursor::new(Vec::new())), None);
    }

    #[test]
    fn nothing_to_read_gives_none() {
        assert_eq!(session_title(&b""[..]), None);
        let only_tool_result =
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#;
        assert_eq!(session_title(only_tool_result.as_bytes()), None);
    }

    #[test]
    fn long_titles_are_cut_by_character_not_byte() {
        let long = format!(
            r#"{{"type":"ai-title","aiTitle":"{}"}}"#,
            "Überarbeitung ".repeat(6)
        );
        let title = session_title(long.as_bytes()).unwrap();
        assert_eq!(title.chars().count(), 48);
        assert!(title.ends_with('…'));
    }
}
