//! How much of the account's five-hour session and week is used: fetched
//! from Anthropic with Claude Code's own sign-in, or read from the cache
//! Claude Code keeps in `~/.claude.json`, whichever is newer. Claude Code
//! fetches only for its `/usage` screen and a few occasional checks, so its
//! cache alone is often an hour or more old even with sessions running.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::config::Warnings;

/// Older than this, the numbers go grey and nothing warns from them.
const FRESH_FOR: i64 = 60 * 60;
const WEEK: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    /// Percent used, 0 to 100.
    pub used: f64,
    /// When it resets, in seconds since 1970.
    pub resets: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Usage {
    pub session: Option<Window>,
    pub week: Option<Window>,
    /// When Claude Code fetched it, in seconds since 1970.
    pub fetched: i64,
}

/// The wall clock, with the local time zone's offset at any moment.
#[derive(Clone, Copy)]
pub struct Clock {
    pub now: i64,
    pub offset: fn(i64) -> i64,
}

impl Clock {
    pub fn local() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        Self {
            now,
            offset: local_offset,
        }
    }

    pub fn minute_of_day(&self) -> u32 {
        ((self.now + (self.offset)(self.now)).rem_euclid(86_400) / 60) as u32
    }
}

pub fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".claude.json"))
}

/// Reads and parses the file: a few hundred kilobytes, so off the main
/// thread.
pub fn read() -> Option<Usage> {
    parse(&std::fs::read_to_string(path()?).ok()?)
}

pub fn parse(text: &str) -> Option<Usage> {
    let json: Value = serde_json::from_str(text).ok()?;
    let cached = &json["cachedUsageUtilization"];
    windows(
        &cached["utilization"],
        cached["fetchedAtMs"].as_i64()? / 1000,
    )
}

/// The two windows out of what the usage endpoint answers, which is also
/// what Claude Code caches.
fn windows(utilization: &Value, fetched: i64) -> Option<Usage> {
    let window = |key: &str| {
        let window = &utilization[key];
        Some(Window {
            used: window["utilization"].as_f64()?,
            resets: timestamp(window["resets_at"].as_str()?)?,
        })
    };
    let usage = Usage {
        session: window("five_hour"),
        week: window("seven_day"),
        fetched,
    };
    (usage.session.is_some() || usage.week.is_some()).then_some(usage)
}

/// Why a fetch got nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// No plan sign-in in the Keychain: an API key, or signed out.
    NoSignIn,
    /// The sign-in has run out. Claude Code renews it when it next runs;
    /// Peal never does, since renewing replaces the one Claude Code holds.
    Expired,
    Unreachable,
    /// Any answer but 200, such as 429 when asked too often.
    Refused(u16),
}

const ENDPOINT: &str = "https://api.anthropic.com/api/oauth/usage";

/// Whether Claude Code's sign-in has ended, from what each fetch found:
/// Anthropic refused it, or it stayed expired across half an hour of a
/// session working, which renews it whenever it can.
#[derive(Debug, Default)]
pub struct SignIn {
    expired_while_working: u32,
    said: bool,
}

/// Fetches come every five minutes while a session works, so six is half an
/// hour: past any one long tool call that makes no request of its own.
const EXPIRED_FETCHES: u32 = 6;

impl SignIn {
    /// True once, the first time it's clear the sign-in has ended, and
    /// again only after a fetch has worked since.
    pub fn note(&mut self, got: Result<(), Trouble>, working: bool) -> bool {
        match got {
            Ok(()) | Err(Trouble::NoSignIn) => {
                *self = Self::default();
                false
            }
            Err(Trouble::Refused(401)) => self.say(),
            Err(Trouble::Expired) if working => {
                self.expired_while_working += 1;
                self.expired_while_working >= EXPIRED_FETCHES && self.say()
            }
            Err(_) => false,
        }
    }

    fn say(&mut self) -> bool {
        !std::mem::replace(&mut self.said, true)
    }
}

/// Asks Anthropic, as Claude Code's `/usage` does, with the sign-in Claude
/// Code keeps in the Keychain. The token is read through `security`, as
/// Claude Code reads it, so macOS doesn't ask; it goes to curl on stdin, so
/// it is never in a process's arguments; and it isn't kept. Blocks for up
/// to ten seconds: off the main thread.
pub fn fetch(now: i64) -> Result<Usage, Trouble> {
    let token = sign_in(now)?;
    let mut curl = Command::new("/usr/bin/curl")
        .args([
            "-sS",
            "--max-time",
            "10",
            "-H",
            "@-",
            "-w",
            "\n%{http_code}",
            ENDPOINT,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Trouble::Unreachable)?;
    let headers = format!(
        "Authorization: Bearer {token}\nanthropic-beta: oauth-2025-04-20\nContent-Type: application/json\n"
    );
    drop(token);
    if let Some(mut stdin) = curl.stdin.take() {
        let _ = stdin.write_all(headers.as_bytes());
    }
    drop(headers);
    let output = curl.wait_with_output().map_err(|_| Trouble::Unreachable)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, status) = text.rsplit_once('\n').ok_or(Trouble::Unreachable)?;
    match status.trim().parse::<u16>() {
        Ok(200) => {}
        Ok(0) | Err(_) => return Err(Trouble::Unreachable),
        Ok(code) => return Err(Trouble::Refused(code)),
    }
    let json: Value = serde_json::from_str(body).map_err(|_| Trouble::Refused(200))?;
    windows(&json, now).ok_or(Trouble::Refused(200))
}

/// Claude Code's access token, if it has a minute left.
fn sign_in(now: i64) -> Result<String, Trouble> {
    // An app started at login may have only LOGNAME.
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .map_err(|_| Trouble::NoSignIn)?;
    let output = Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-a",
            &user,
            "-w",
            "-s",
            "Claude Code-credentials",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| Trouble::NoSignIn)?;
    let json: Value = serde_json::from_slice(&output.stdout).map_err(|_| Trouble::NoSignIn)?;
    let oauth = &json["claudeAiOauth"];
    let token = oauth["accessToken"].as_str().ok_or(Trouble::NoSignIn)?;
    let expires = oauth["expiresAt"].as_i64().unwrap_or(i64::MAX) / 1000;
    if expires <= now + 60 {
        return Err(Trouble::Expired);
    }
    Ok(token.to_string())
}

/// What the gauge and its strip show.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageView {
    /// 0 to 1.
    pub session: f64,
    pub week: f64,
    pub session_pct: String,
    pub week_pct: String,
    pub session_reset: String,
    pub week_reset: String,
    /// How old the numbers are, and why, if they're old.
    pub freshness: String,
    /// Too old to trust: everything greys.
    pub stale: bool,
    /// The session's reset has passed since the fetch: its number is
    /// last window's.
    pub session_over: bool,
    pub tooltip: String,
}

/// `trouble` is why the last fetch got nothing, said when the numbers are
/// old.
pub fn view(usage: &Usage, clock: Clock, trouble: Option<Trouble>) -> UsageView {
    let age = clock.now - usage.fetched;
    let stale = age >= FRESH_FOR;
    let session = usage.session;
    let session_over = session.is_some_and(|w| w.resets <= clock.now);
    let share = |w: Option<Window>| w.map_or(0.0, |w| (w.used / 100.0).clamp(0.0, 1.0));
    let pct = |w: Option<Window>| w.map_or("—".to_string(), |w| format!("{}%", w.used.round()));
    let session_reset = match session {
        None => "Not reported".to_string(),
        Some(_) if session_over => "Reset since this was fetched".to_string(),
        Some(w) => format!(
            "Resets in {} · {}",
            duration(w.resets - clock.now),
            time_of_day(w.resets, clock)
        ),
    };
    let week_reset = match usage.week {
        None => "Not reported".to_string(),
        Some(w) => {
            let days = local(w.resets, clock).0 - local(clock.now, clock).0;
            let when = format!("Resets {}", day_and_time(w.resets, clock));
            if days >= 2 {
                format!("{when} · in {days} days")
            } else {
                when
            }
        }
    };
    let ago = match age {
        ..60 => "just now".to_string(),
        60..3600 => format!("{} min ago", age / 60),
        _ => format!("{} h ago", age / 3600),
    };
    let why = match trouble.filter(|_| stale) {
        None => String::new(),
        Some(Trouble::NoSignIn) => " · Claude Code isn't signed in to a plan".into(),
        Some(Trouble::Expired) => " · its sign-in renews when a session runs".into(),
        Some(Trouble::Unreachable) => " · can't reach Anthropic".into(),
        Some(Trouble::Refused(401)) => " · its sign-in was refused: claude auth login".into(),
        Some(Trouble::Refused(code)) => format!(" · Anthropic answered {code}"),
    };
    let freshness = format!("Updated {ago}{why}");
    UsageView {
        session: share(session),
        week: share(usage.week),
        session_pct: pct(session),
        week_pct: pct(usage.week),
        tooltip: format!(
            "Session {} used · week {} used",
            pct(session),
            pct(usage.week)
        ),
        session_reset,
        week_reset,
        freshness,
        stale,
        session_over,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Session(u8),
    Week(u8),
    Pace,
}

/// The warnings already given, each for the window it was given in, so it
/// comes again only after that window resets.
#[derive(Debug, Default)]
pub struct Warned(Vec<(Step, i64)>);

/// Claude Code's reset times move by a second or so between fetches, and
/// windows are hours apart, so a reset this close is the same window.
const SAME_WINDOW: i64 = 60 * 60;

impl Warned {
    fn has(&self, step: Step, resets: i64) -> bool {
        self.0
            .iter()
            .any(|(s, r)| *s == step && (r - resets).abs() < SAME_WINDOW)
    }

    fn note(&mut self, step: Step, resets: i64) {
        if !self.has(step, resets) {
            self.0.push((step, resets));
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Warning {
    pub title: String,
    pub body: String,
}

/// What a fresh reading should say, once per window: each of the
/// session's and the week's thresholds as it's crossed, and the week's
/// pace, when it would run out well before it resets. Old numbers say
/// nothing. One reading says one thing, since a second arrival would
/// replace the first: the session carries the week in its body.
pub fn warning(usage: &Usage, clock: Clock, warned: &mut Warned, at: &Warnings) -> Option<Warning> {
    if clock.now - usage.fetched >= FRESH_FOR {
        return None;
    }
    warned.0.retain(|(_, resets)| *resets > clock.now);
    let live = |w: Option<Window>| w.filter(|w| w.resets > clock.now);
    // The highest threshold reached, unless it was already said.
    let crossed = |w: Window, limits: &[u8], step: fn(u8) -> Step| {
        limits
            .iter()
            .copied()
            .filter(|limit| w.used >= f64::from(*limit))
            .max()
            .filter(|limit| !warned.has(step(*limit), w.resets))
    };
    let week = live(usage.week);
    let pace = week
        .filter(|_| at.pace)
        .and_then(|w| run_out(w, clock.now, at))
        .map(|at| when(at, clock));
    let week_crossed = week.and_then(|w| crossed(w, &at.week, Step::Week));
    let pace_new = week.is_some_and(|w| pace.is_some() && !warned.has(Step::Pace, w.resets));
    let session = live(usage.session)
        .and_then(|w| crossed(w, &at.session, Step::Session).map(|limit| (w, limit)));
    if session.is_none() && week_crossed.is_none() && !pace_new {
        return None;
    }
    // Past 90 there's no 75 left to hear about.
    let below = |limits: &[u8], crossed: u8| -> Vec<u8> {
        limits.iter().copied().filter(|l| *l <= crossed).collect()
    };
    if let Some(w) = week {
        for limit in week_crossed.map_or(vec![], |c| below(&at.week, c)) {
            warned.note(Step::Week(limit), w.resets);
        }
        if pace.is_some() {
            warned.note(Step::Pace, w.resets);
        }
    }
    if let Some((s, limit)) = session {
        for limit in below(&at.session, limit) {
            warned.note(Step::Session(limit), s.resets);
        }
        let title = format!(
            "Session at {}% · resets in {}",
            s.used.round(),
            duration(s.resets - clock.now)
        );
        let body = match (week, &pace) {
            (Some(w), Some(pace)) => format!("Week at {}% · runs out {pace}", w.used.round()),
            (Some(w), None) => format!("The week is at {}%", w.used.round()),
            (None, _) => "Claude Code pauses when it's used up".into(),
        };
        return Some(Warning { title, body });
    }
    let w = week?;
    Some(Warning {
        title: format!(
            "Week at {}% · resets {}",
            w.used.round(),
            day_and_time(w.resets, clock)
        ),
        body: match (pace, live(usage.session)) {
            (Some(pace), _) => format!("At this pace it runs out {pace}"),
            (None, Some(s)) => format!("This session is at {}%", s.used.round()),
            (None, None) => "Claude Code pauses when it's used up".into(),
        },
    })
}

/// When the week runs out at the rate it has been used, if that is well
/// before it resets. Only past the pace's starting point, so a busy Monday
/// doesn't sound like the week running out.
fn run_out(week: Window, now: i64, at: &Warnings) -> Option<i64> {
    let elapsed = WEEK - (week.resets - now);
    if week.used < f64::from(at.pace_from) || elapsed <= 0 || week.used >= 100.0 {
        return None;
    }
    let per_second = week.used / elapsed as f64;
    let at_end = now + ((100.0 - week.used) / per_second) as i64;
    (at_end < week.resets - i64::from(at.pace_hours_early) * 3600).then_some(at_end)
}

/// `38 min`, `1 h 12 min`, `3 h`.
fn duration(secs: i64) -> String {
    let minutes = (secs.max(0) + 59) / 60;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// A moment in local time: (days since 1970, seconds into that day).
fn local(at: i64, clock: Clock) -> (i64, i64) {
    let local = at + (clock.offset)(at);
    (local.div_euclid(86_400), local.rem_euclid(86_400))
}

pub fn time_of_day(at: i64, clock: Clock) -> String {
    let (_, secs) = local(at, clock);
    format!("{:02}:{:02}", secs / 3600, secs / 60 % 60)
}

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// `today`, `tomorrow`, or the weekday.
fn day(at: i64, clock: Clock) -> String {
    let (day, _) = local(at, clock);
    let (today, _) = local(clock.now, clock);
    match day - today {
        0 => "today".into(),
        1 => "tomorrow".into(),
        // 1 January 1970 was a Thursday.
        _ => DAYS[(day + 4).rem_euclid(7) as usize].into(),
    }
}

fn day_and_time(at: i64, clock: Clock) -> String {
    format!("{} {}", day(at, clock), time_of_day(at, clock))
}

/// `this evening`, `tomorrow morning`, `Wednesday night`. The small hours
/// are the night before, as people say it.
fn when(at: i64, clock: Clock) -> String {
    let (_, secs) = local(at, clock);
    let (part, day_of) = match secs / 3600 {
        5..12 => ("morning", at),
        12..17 => ("afternoon", at),
        17..22 => ("evening", at),
        22.. => ("night", at),
        _ => ("night", at - 6 * 3600),
    };
    match day(day_of, clock).as_str() {
        "today" if part == "night" => "tonight".into(),
        "today" => format!("this {part}"),
        day => format!("{day} {part}"),
    }
}

/// `2026-12-06T15:30:00.535051+00:00`, in seconds since 1970.
fn timestamp(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let zone = text
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone {
        "Z" | "" => 0,
        _ => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let hours: i64 = zone.get(1..3)?.parse().ok()?;
            let minutes: i64 = zone.get(4..6)?.parse().ok()?;
            sign * (hours * 3600 + minutes * 60)
        }
    };
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era_days - 719_468
}

#[repr(C)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
    gmtoff: std::ffi::c_long,
    zone: *const std::ffi::c_char,
}

unsafe extern "C" {
    fn localtime_r(time: *const i64, result: *mut Tm) -> *mut Tm;
}

/// The local zone's offset from UTC at that moment, summer time included.
fn local_offset(at: i64) -> i64 {
    let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
    // SAFETY: localtime_r fills the struct it's given, and the pointers live
    // for the call.
    let filled = unsafe { localtime_r(&at, tm.as_mut_ptr()) };
    if filled.is_null() {
        return 0;
    }
    unsafe { tm.assume_init() }.gmtoff
}

#[cfg(test)]
mod sign_in_tests {
    use super::*;

    #[test]
    fn an_ended_sign_in_is_said_once_until_it_works_again() {
        let mut sign_in = SignIn::default();
        assert!(sign_in.note(Err(Trouble::Refused(401)), false));
        assert!(!sign_in.note(Err(Trouble::Refused(401)), true));
        assert!(!sign_in.note(Ok(()), true));
        assert!(sign_in.note(Err(Trouble::Refused(401)), false));

        let mut sign_in = SignIn::default();
        // Expired with nothing working is only Claude Code not running.
        for _ in 0..20 {
            assert!(!sign_in.note(Err(Trouble::Expired), false));
        }
        for _ in 0..EXPIRED_FETCHES - 1 {
            assert!(!sign_in.note(Err(Trouble::Expired), true));
        }
        assert!(sign_in.note(Err(Trouble::Expired), true));
        assert!(!sign_in.note(Err(Trouble::Expired), true));
        assert!(!sign_in.note(Err(Trouble::Refused(429)), true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saturday 5 December 2026, 18:00 UTC, in a zone an hour ahead.
    const NOW: i64 = 1_796_493_600;

    fn clock(now: i64) -> Clock {
        Clock {
            now,
            offset: |_| 3600,
        }
    }

    fn usage(session: f64, week: f64, week_resets_in: i64) -> Usage {
        Usage {
            session: Some(Window {
                used: session,
                resets: NOW + 38 * 60,
            }),
            week: Some(Window {
                used: week,
                resets: NOW + week_resets_in,
            }),
            fetched: NOW - 4 * 60,
        }
    }

    #[test]
    fn claude_codes_cache_is_read_as_it_writes_it() {
        let text = r#"{"cachedUsageUtilization": {"fetchedAtMs": 1796553265644,
            "utilization": {"five_hour": {"utilization": 0, "resets_at": "2026-12-06T15:30:00.535051+00:00"},
            "seven_day": {"utilization": 13, "resets_at": "2026-12-12T20:00:00.535072+00:00"},
            "seven_day_opus": null}}}"#;
        let usage = parse(text).unwrap();
        assert_eq!(usage.fetched, 1_796_553_265);
        assert_eq!(usage.session.unwrap().used, 0.0);
        assert_eq!(usage.session.unwrap().resets, 1_796_571_000);
        assert_eq!(usage.week.unwrap().used, 13.0);
        assert_eq!(parse(r#"{"numStartups": 4}"#), None);
        assert_eq!(timestamp("2026-12-06T16:30:00+01:00"), Some(1_796_571_000));
        assert_eq!(timestamp("2026-12-06T15:30:00Z"), Some(1_796_571_000));
        // The endpoint answers the same shape, bare.
        let answer: Value = serde_json::from_str(
            r#"{"five_hour": {"utilization": 30.0, "resets_at": "2026-12-06T15:30:00.789432+00:00"},
            "seven_day": {"utilization": 17.0, "resets_at": "2026-12-12T20:00:00.789453+00:00"}}"#,
        )
        .unwrap();
        let fetched = windows(&answer, NOW).unwrap();
        assert_eq!(fetched.session.unwrap().used, 30.0);
        assert_eq!(fetched.week.unwrap().used, 17.0);
        assert_eq!(fetched.fetched, NOW);
    }

    #[test]
    fn the_strip_says_when_each_resets_and_how_old_it_is() {
        let fresh = usage(43.0, 6.0, 5 * 86_400 + 15 * 3600);
        let v = view(&fresh, clock(NOW), Some(Trouble::Unreachable));
        assert_eq!(v.session_pct, "43%");
        assert_eq!(v.session_reset, "Resets in 38 min · 19:38");
        assert_eq!(v.week_reset, "Resets Friday 10:00 · in 6 days");
        // A failed fetch is only news once the numbers are old.
        assert_eq!(v.freshness, "Updated 4 min ago");
        assert!(!v.stale);
        assert!((v.week - 0.06).abs() < 1e-9);

        let mut old = usage(43.0, 6.0, 20 * 3600);
        old.fetched = NOW - 2 * 3600;
        let v = view(&old, clock(NOW + 3600), Some(Trouble::Expired));
        assert!(v.stale && v.session_over);
        assert_eq!(v.session_reset, "Reset since this was fetched");
        assert_eq!(v.week_reset, "Resets tomorrow 15:00");
        assert_eq!(
            v.freshness,
            "Updated 3 h ago · its sign-in renews when a session runs"
        );
        assert_eq!(
            view(&old, clock(NOW + 3600), Some(Trouble::Refused(429))).freshness,
            "Updated 3 h ago · Anthropic answered 429"
        );
    }

    /// The default thresholds, with the session's or the week's turned off.
    fn on(session: bool, week: bool) -> Warnings {
        let mut at = Warnings::default();
        if !session {
            at.session.clear();
        }
        if !week {
            at.week.clear();
            at.pace = false;
        }
        at
    }

    #[test]
    fn thresholds_come_from_the_settings_and_each_says_once() {
        let at = Warnings {
            session: vec![50, 80],
            ..Warnings::default()
        };
        let mut warned = Warned::default();
        let at_55 = usage(55.0, 0.0, 5 * 86_400);
        assert!(warning(&at_55, clock(NOW), &mut warned, &at).is_some());
        assert!(warning(&at_55, clock(NOW), &mut warned, &at).is_none());
        let at_85 = usage(85.0, 0.0, 5 * 86_400);
        assert!(warning(&at_85, clock(NOW), &mut warned, &at).is_some());
        assert!(warning(&at_85, clock(NOW), &mut warned, &at).is_none());
        // Off: nothing, however high.
        let none = Warnings {
            session: vec![],
            week: vec![],
            pace: false,
            ..Warnings::default()
        };
        let at_99 = usage(99.0, 99.0, 86_400);
        assert!(warning(&at_99, clock(NOW), &mut Warned::default(), &none).is_none());
    }

    #[test]
    fn the_session_warns_once_at_90() {
        let mut warned = Warned::default();
        let at_91 = usage(91.0, 84.0, 5 * 86_400);
        let first = warning(&at_91, clock(NOW), &mut warned, &on(true, false));
        assert_eq!(
            first,
            Some(Warning {
                title: "Session at 91% · resets in 38 min".into(),
                body: "The week is at 84%".into(),
            })
        );
        assert!(warning(&at_91, clock(NOW), &mut warned, &on(true, false)).is_none());
        assert!(
            warning(
                &usage(89.0, 0.0, 86_400),
                clock(NOW),
                &mut Warned::default(),
                &on(true, true)
            )
            .is_none()
        );
        assert!(
            warning(
                &at_91,
                clock(NOW),
                &mut Warned::default(),
                &on(false, false)
            )
            .is_none()
        );
    }

    #[test]
    fn the_week_warns_at_75_then_90_and_says_when_the_pace_runs_out() {
        let mut warned = Warned::default();
        // 86% used with 70% of the week gone: at that rate it's gone in
        // under a day, two days before the reset.
        let ahead = usage(20.0, 86.0, (WEEK as f64 * 0.3) as i64);
        let first = warning(&ahead, clock(NOW), &mut warned, &on(true, true));
        let first = first.unwrap();
        assert_eq!(first.title, "Week at 86% · resets Monday 21:24");
        assert_eq!(first.body, "At this pace it runs out tomorrow afternoon");
        assert!(warning(&ahead, clock(NOW), &mut warned, &on(true, true)).is_none());
        let later = usage(20.0, 91.0, (WEEK as f64 * 0.3) as i64);
        let second = warning(&later, clock(NOW), &mut warned, &on(true, true));
        assert!(second.unwrap().title.starts_with("Week at 91%"));

        // On pace: 76% with most of the week gone says 75 once, no pace.
        let even = usage(30.0, 76.0, 86_400);
        let said = warning(&even, clock(NOW), &mut Warned::default(), &on(true, true));
        assert_eq!(said.unwrap().body, "This session is at 30%");
    }

    #[test]
    fn the_pace_alone_warns_before_75() {
        // 60% used on day two of the week.
        let early = usage(0.0, 60.0, 5 * 86_400);
        let said = warning(&early, clock(NOW), &mut Warned::default(), &on(true, true));
        assert_eq!(
            said.unwrap().body,
            "At this pace it runs out tomorrow night"
        );
        assert_eq!(
            run_out(
                Window {
                    used: 40.0,
                    resets: NOW + 86_400
                },
                NOW,
                &Warnings::default()
            ),
            None
        );
    }

    #[test]
    fn the_session_and_week_crossing_together_say_one_thing() {
        let mut warned = Warned::default();
        let both = usage(93.0, 86.0, (WEEK as f64 * 0.3) as i64);
        let said = warning(&both, clock(NOW), &mut warned, &on(true, true)).unwrap();
        assert_eq!(said.title, "Session at 93% · resets in 38 min");
        assert_eq!(said.body, "Week at 86% · runs out tomorrow afternoon");
        assert_eq!(
            warning(&both, clock(NOW), &mut warned, &on(true, true)),
            None
        );
    }

    #[test]
    fn a_reset_that_moves_a_second_between_fetches_is_the_same_window() {
        let mut warned = Warned::default();
        let mut at_91 = usage(91.0, 0.0, 5 * 86_400);
        assert!(warning(&at_91, clock(NOW), &mut warned, &on(true, true)).is_some());
        at_91.session.as_mut().unwrap().resets += 1;
        assert_eq!(
            warning(&at_91, clock(NOW), &mut warned, &on(true, true)),
            None
        );
        at_91.session.as_mut().unwrap().resets += 5 * 3600;
        assert!(warning(&at_91, clock(NOW), &mut warned, &on(true, true)).is_some());
    }

    #[test]
    fn old_numbers_warn_about_nothing() {
        let mut old = usage(95.0, 95.0, 86_400);
        old.fetched = NOW - 2 * 3600;
        assert!(warning(&old, clock(NOW), &mut Warned::default(), &on(true, true)).is_none());
    }
}
