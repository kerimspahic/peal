//! How much of the account's five-hour session and week is used, from the
//! cache Claude Code keeps in `~/.claude.json`. Peal makes no calls and
//! holds no key, so the numbers are as fresh as Claude Code's last fetch,
//! and every view says how old they are. Claude Code fetches them for its
//! `/usage` screen and a few occasional checks, not with every request, so
//! an hour or more old is common even with sessions running.

use std::path::PathBuf;

use serde_json::Value;

/// Older than this, the numbers go grey and nothing warns from them.
const FRESH_FOR: i64 = 60 * 60;
/// The session ring turns clay here, as the context ring does.
pub const HOT: f64 = 0.8;
const SESSION_WARN: f64 = 90.0;
const WEEK_WARN: [f64; 2] = [75.0, 90.0];
/// The pace only counts once this much of the week is used, so a busy
/// Monday doesn't sound like the week running out.
const PACE_FROM: f64 = 50.0;
/// And only when it would run out this long before the reset.
const PACE_EARLY: i64 = 12 * 60 * 60;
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
    let window = |key: &str| {
        let window = &cached["utilization"][key];
        Some(Window {
            used: window["utilization"].as_f64()?,
            resets: timestamp(window["resets_at"].as_str()?)?,
        })
    };
    let usage = Usage {
        session: window("five_hour"),
        week: window("seven_day"),
        fetched: cached["fetchedAtMs"].as_i64()? / 1000,
    };
    (usage.session.is_some() || usage.week.is_some()).then_some(usage)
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
    /// Where the numbers come from and how old they are.
    pub freshness: String,
    /// Too old to trust: everything greys.
    pub stale: bool,
    /// The session's reset has passed since the fetch: its number is
    /// last window's.
    pub session_over: bool,
    pub tooltip: String,
}

pub fn view(usage: &Usage, clock: Clock) -> UsageView {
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
    let freshness = if stale {
        format!("From Claude Code, {ago} · /usage there refreshes it")
    } else {
        format!("From Claude Code, {ago}")
    };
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
    Session,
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

/// What a fresh reading should say, once per window: the session at 90%;
/// the week at 75% and at 90%; and the week's pace, when it would run out
/// well before it resets. Old numbers say nothing. One reading says one
/// thing, since a second arrival would replace the first: the session
/// carries the week in its body.
pub fn warning(
    usage: &Usage,
    clock: Clock,
    warned: &mut Warned,
    session_on: bool,
    week_on: bool,
) -> Option<Warning> {
    if clock.now - usage.fetched >= FRESH_FOR {
        return None;
    }
    warned.0.retain(|(_, resets)| *resets > clock.now);
    let live = |w: Option<Window>| w.filter(|w| w.resets > clock.now);
    let week = live(usage.week).filter(|_| week_on);
    let pace = week
        .and_then(|w| run_out(w, clock.now))
        .map(|at| when(at, clock));
    let crossed = week.and_then(|w| {
        WEEK_WARN
            .iter()
            .rev()
            .find(|limit| w.used >= **limit)
            .map(|limit| *limit as u8)
            .filter(|limit| !warned.has(Step::Week(*limit), w.resets))
    });
    let pace_new = week.is_some_and(|w| pace.is_some() && !warned.has(Step::Pace, w.resets));
    let session = live(usage.session)
        .filter(|w| session_on && w.used >= SESSION_WARN && !warned.has(Step::Session, w.resets));
    if session.is_none() && crossed.is_none() && !pace_new {
        return None;
    }
    if let Some(w) = week {
        // Past 90 there's no 75 left to hear about.
        for step in WEEK_WARN
            .iter()
            .filter(|l| crossed.is_some_and(|c| **l as u8 <= c))
        {
            warned.note(Step::Week(*step as u8), w.resets);
        }
        if pace.is_some() {
            warned.note(Step::Pace, w.resets);
        }
    }
    if let Some(s) = session {
        warned.note(Step::Session, s.resets);
        let title = format!(
            "Session at {}% · resets in {}",
            s.used.round(),
            duration(s.resets - clock.now)
        );
        let body = match (live(usage.week), &pace) {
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
/// before it resets.
fn run_out(week: Window, now: i64) -> Option<i64> {
    let elapsed = WEEK - (week.resets - now);
    if week.used < PACE_FROM || elapsed <= 0 || week.used >= 100.0 {
        return None;
    }
    let per_second = week.used / elapsed as f64;
    let at = now + ((100.0 - week.used) / per_second) as i64;
    (at < week.resets - PACE_EARLY).then_some(at)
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

fn time_of_day(at: i64, clock: Clock) -> String {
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
    }

    #[test]
    fn the_strip_says_when_each_resets_and_how_old_it_is() {
        let v = view(&usage(43.0, 6.0, 5 * 86_400 + 15 * 3600), clock(NOW));
        assert_eq!(v.session_pct, "43%");
        assert_eq!(v.session_reset, "Resets in 38 min · 19:38");
        assert_eq!(v.week_reset, "Resets Friday 10:00 · in 6 days");
        assert_eq!(v.freshness, "From Claude Code, 4 min ago");
        assert!(!v.stale);
        assert!((v.week - 0.06).abs() < 1e-9);

        let mut old = usage(43.0, 6.0, 20 * 3600);
        old.fetched = NOW - 2 * 3600;
        let v = view(&old, clock(NOW + 3600));
        assert!(v.stale && v.session_over);
        assert_eq!(v.session_reset, "Reset since this was fetched");
        assert_eq!(v.week_reset, "Resets tomorrow 15:00");
        assert_eq!(
            v.freshness,
            "From Claude Code, 3 h ago · /usage there refreshes it"
        );
    }

    #[test]
    fn the_session_warns_once_at_90() {
        let mut warned = Warned::default();
        let at_91 = usage(91.0, 84.0, 5 * 86_400);
        let first = warning(&at_91, clock(NOW), &mut warned, true, false);
        assert_eq!(
            first,
            Some(Warning {
                title: "Session at 91% · resets in 38 min".into(),
                body: "The week is at 84%".into(),
            })
        );
        assert!(warning(&at_91, clock(NOW), &mut warned, true, false).is_none());
        assert!(
            warning(
                &usage(89.0, 0.0, 86_400),
                clock(NOW),
                &mut Warned::default(),
                true,
                true
            )
            .is_none()
        );
        assert!(warning(&at_91, clock(NOW), &mut Warned::default(), false, false).is_none());
    }

    #[test]
    fn the_week_warns_at_75_then_90_and_says_when_the_pace_runs_out() {
        let mut warned = Warned::default();
        // 86% used with 70% of the week gone: at that rate it's gone in
        // under a day, two days before the reset.
        let ahead = usage(20.0, 86.0, (WEEK as f64 * 0.3) as i64);
        let first = warning(&ahead, clock(NOW), &mut warned, true, true);
        let first = first.unwrap();
        assert_eq!(first.title, "Week at 86% · resets Monday 21:24");
        assert_eq!(first.body, "At this pace it runs out tomorrow afternoon");
        assert!(warning(&ahead, clock(NOW), &mut warned, true, true).is_none());
        let later = usage(20.0, 91.0, (WEEK as f64 * 0.3) as i64);
        let second = warning(&later, clock(NOW), &mut warned, true, true);
        assert!(second.unwrap().title.starts_with("Week at 91%"));

        // On pace: 76% with most of the week gone says 75 once, no pace.
        let even = usage(30.0, 76.0, 86_400);
        let said = warning(&even, clock(NOW), &mut Warned::default(), true, true);
        assert_eq!(said.unwrap().body, "This session is at 30%");
    }

    #[test]
    fn the_pace_alone_warns_before_75() {
        // 60% used on day two of the week.
        let early = usage(0.0, 60.0, 5 * 86_400);
        let said = warning(&early, clock(NOW), &mut Warned::default(), true, true);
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
                NOW
            ),
            None
        );
    }

    #[test]
    fn the_session_and_week_crossing_together_say_one_thing() {
        let mut warned = Warned::default();
        let both = usage(93.0, 86.0, (WEEK as f64 * 0.3) as i64);
        let said = warning(&both, clock(NOW), &mut warned, true, true).unwrap();
        assert_eq!(said.title, "Session at 93% · resets in 38 min");
        assert_eq!(said.body, "Week at 86% · runs out tomorrow afternoon");
        assert_eq!(warning(&both, clock(NOW), &mut warned, true, true), None);
    }

    #[test]
    fn a_reset_that_moves_a_second_between_fetches_is_the_same_window() {
        let mut warned = Warned::default();
        let mut at_91 = usage(91.0, 0.0, 5 * 86_400);
        assert!(warning(&at_91, clock(NOW), &mut warned, true, true).is_some());
        at_91.session.as_mut().unwrap().resets += 1;
        assert_eq!(warning(&at_91, clock(NOW), &mut warned, true, true), None);
        at_91.session.as_mut().unwrap().resets += 5 * 3600;
        assert!(warning(&at_91, clock(NOW), &mut warned, true, true).is_some());
    }

    #[test]
    fn old_numbers_warn_about_nothing() {
        let mut old = usage(95.0, 95.0, 86_400);
        old.fetched = NOW - 2 * 3600;
        assert!(warning(&old, clock(NOW), &mut Warned::default(), true, true).is_none());
    }
}
