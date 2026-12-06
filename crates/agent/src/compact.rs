//! Where Claude Code compacts a session: 33k tokens short of the
//! auto-compact window, as its own threshold has it (room for a 20k reply
//! plus a 13k buffer). The window: a number set with `/autocompact` (or by
//! hand) in the settings wins, up to the model's whole context; otherwise
//! ("auto", or nothing set) it's the window Claude Code serves for the
//! model, else the model's whole context.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// `~/.claude.json` is large and rewritten often: read it at most this often.
const SERVED_FOR: Duration = Duration::from_secs(60);

static SERVED: Mutex<Option<(Instant, Value)>> = Mutex::new(None);

/// What Claude Code keeps free below the window: the most a reply may
/// write, capped at 20k, which every current model reaches.
const REPLY_ROOM: u64 = 20_000;
const BUFFER: u64 = 13_000;

/// The tokens at which a session on `model`, started in `folder`, compacts.
pub fn point(model: &str, folder: &str) -> u64 {
    let model = canonical(model);
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let files = [
        home.join(".claude/settings.json"),
        Path::new(folder).join(".claude/settings.json"),
        Path::new(folder).join(".claude/settings.local.json"),
    ];
    // The project's files win over the user's, the local one over both.
    let settings: Vec<Value> = files
        .iter()
        .rev()
        .filter_map(|file| std::fs::read(file).ok())
        .filter_map(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .collect();
    let set = settings
        .iter()
        .find_map(|settings| configured(settings, &model));
    let env = |name: &str| {
        settings
            .iter()
            .find_map(|settings| settings["env"][name].as_str().map(String::from))
            .or_else(|| std::env::var(name).ok())
            .and_then(|value| value.trim().parse::<f64>().ok())
    };
    let whole = whole(&model);
    let window = match env("CLAUDE_CODE_AUTO_COMPACT_WINDOW") {
        Some(tokens) if tokens > 0.0 => (tokens as u64).min(whole),
        _ => match set {
            Some(Setting::Tokens(tokens)) => tokens.min(whole),
            Some(Setting::Auto) | None => served(&home, &model)
                .filter(|_| whole == 1_000_000)
                .filter(|served| (300_000..=1_000_000).contains(served))
                .unwrap_or(whole),
        },
    };
    threshold(window, env("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE"))
}

/// Claude Code's own threshold for a window, with its percentage override.
fn threshold(window: u64, percent: Option<f64>) -> u64 {
    let point = window.saturating_sub(REPLY_ROOM + BUFFER);
    match percent {
        Some(percent) if percent > 0.0 && percent <= 100.0 => {
            point.min((window.saturating_sub(REPLY_ROOM) as f64 * percent / 100.0).floor() as u64)
        }
        _ => point,
    }
}

enum Setting {
    Tokens(u64),
    Auto,
}

/// What one settings file says for the model: its own entry under
/// `modelSettings` replaces the top-level `autoCompactWindow`.
fn configured(settings: &Value, model: &str) -> Option<Setting> {
    let read = |value: &Value| match value {
        Value::Number(n) => n.as_u64().map(Setting::Tokens),
        Value::String(s) if s == "auto" => Some(Setting::Auto),
        _ => None,
    };
    read(&settings["modelSettings"][model]["autoCompactWindow"])
        .or_else(|| read(&settings["autoCompactWindow"]))
}

/// The window Claude Code tunes for the model, as it caches its served
/// flags; `None` if it serves none, or if this account chose to keep the
/// whole window.
fn served(home: &Path, model: &str) -> Option<u64> {
    let mut cache = SERVED.lock().ok()?;
    let fresh = cache
        .as_ref()
        .is_some_and(|(read, _)| read.elapsed() < SERVED_FOR);
    if !fresh {
        let config = std::fs::read(home.join(".claude.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .unwrap_or(Value::Null);
        *cache = Some((Instant::now(), config));
    }
    let config = &cache.as_ref()?.1;
    let kept = config["lowerAutoWindowKeptProfiles"]
        .as_array()
        .is_some_and(|kept| !kept.is_empty());
    if kept {
        return None;
    }
    ["cachedGrowthBookFeatures", "cachedFeatureFlags"]
        .iter()
        .find_map(|flags| config[flags]["tengu_glimmering_blanket"]["windows"][model].as_u64())
}

/// The model's whole context, as Claude Code itself reports it
/// (`modelUsage.contextWindow` in a headless run's result, checked
/// 2026-12-05): every generation 5 model and Opus 4.8 hold a million; Haiku
/// 4.5 and the other generation 4 models 200,000.
fn whole(model: &str) -> u64 {
    let rest = model.strip_prefix("claude-").unwrap_or(model);
    let mut parts = rest.split('-');
    let family = parts.next().unwrap_or_default();
    let major: u32 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    if major >= 5 || (family == "opus" && major == 4 && minor >= 8) {
        1_000_000
    } else {
        200_000
    }
}

/// The model name settings key on: no `[1m]`, no date.
fn canonical(model: &str) -> String {
    let model = model.split('[').next().unwrap_or(model);
    match model.rsplit_once('-') {
        Some((name, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => {
            name.to_string()
        }
        _ => model.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_model_is_named_as_settings_name_it() {
        assert_eq!(canonical("claude-opus-5-5[1m]"), "claude-opus-5-5");
        assert_eq!(canonical("claude-haiku-4-5-20251001"), "claude-haiku-4-5");
        assert_eq!(canonical("claude-fable-5-2"), "claude-fable-5-2");
    }

    #[test]
    fn the_models_own_setting_replaces_the_top_level_one() {
        let settings = json!({
            "autoCompactWindow": 300000,
            "modelSettings": { "claude-opus-5-5": { "autoCompactWindow": 500000 } },
        });
        let tokens = |model| match configured(&settings, model) {
            Some(Setting::Tokens(n)) => Some(n),
            _ => None,
        };
        assert_eq!(tokens("claude-opus-5-5"), Some(500000));
        assert_eq!(tokens("claude-sonnet-5-5"), Some(300000));
        let auto =
            json!({ "modelSettings": { "claude-opus-5-5": { "autoCompactWindow": "auto" } } });
        assert!(matches!(
            configured(&auto, "claude-opus-5-5"),
            Some(Setting::Auto)
        ));
    }

    #[test]
    fn the_whole_window_is_what_claude_code_reports() {
        for model in [
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-fable-5-2",
            "claude-opus-4-8",
        ] {
            assert_eq!(whole(model), 1_000_000, "{model}");
        }
        assert_eq!(whole("claude-haiku-4-5"), 200_000);
    }
}

#[cfg(test)]
mod point_tests {
    use super::*;

    #[test]
    fn compaction_comes_33k_short_of_the_window_as_claude_code_has_it() {
        // Seen in transcripts: auto compactions at 366.5k to 367.8k on 400k.
        assert_eq!(threshold(400_000, None), 367_000);
        assert_eq!(threshold(1_000_000, None), 967_000);
        assert_eq!(threshold(200_000, None), 167_000);
        assert_eq!(threshold(400_000, Some(50.0)), 190_000);
        assert_eq!(threshold(400_000, Some(95.0)), 361_000);
        assert_eq!(threshold(400_000, Some(0.0)), 367_000);
        assert_eq!(threshold(400_000, Some(150.0)), 367_000);
    }
}
