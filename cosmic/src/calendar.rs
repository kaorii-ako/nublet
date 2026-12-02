//! Today and tomorrow from iCalendar feeds. GNOME's version asked the Shell's calendar server
//! (Evolution and Online Accounts), which COSMIC doesn't run; here you list .ics URLs or files
//! in settings, such as Google Calendar's "secret address in iCal format".

use std::collections::HashSet;

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday};

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub start: DateTime<Local>,
    pub end: DateTime<Local>,
    pub summary: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    Utc,
    Floating,
    Named(chrono_tz::Tz),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Stamp {
    at: NaiveDateTime,
    zone: Zone,
    date_only: bool,
}

impl Stamp {
    fn local(&self, at: NaiveDateTime) -> Option<DateTime<Local>> {
        match self.zone {
            Zone::Utc => Some(Utc.from_utc_datetime(&at).with_timezone(&Local)),
            Zone::Floating => Local.from_local_datetime(&at).earliest(),
            Zone::Named(tz) => tz.from_local_datetime(&at).earliest().map(|d| d.with_timezone(&Local)),
        }
    }
}

struct Property {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Property {
    fn param(&self, key: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }
}

fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if (raw.starts_with(' ') || raw.starts_with('\t')) && !lines.is_empty() {
            lines.last_mut().unwrap().push_str(&raw[1..]);
        } else {
            lines.push(raw.to_string());
        }
    }
    lines
}

fn parse_property(line: &str) -> Option<Property> {
    // The value starts at the first colon outside a quoted parameter.
    let mut quoted = false;
    let colon = line.char_indices().find(|&(_, c)| {
        if c == '"' {
            quoted = !quoted;
        }
        c == ':' && !quoted
    })?.0;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut parts = head.split(';');
    let name = parts.next()?.to_ascii_uppercase();
    let params = parts
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_ascii_uppercase(), v.trim_matches('"').to_string()))
        .collect();
    Some(Property { name, params, value: value.to_string() })
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push(' '),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_stamp(value: &str, tzid: Option<&str>, date_param: bool) -> Option<Stamp> {
    let value = value.trim();
    if date_param || value.len() == 8 {
        let date = NaiveDate::parse_from_str(value, "%Y%m%d").ok()?;
        return Some(Stamp { at: date.and_time(NaiveTime::MIN), zone: Zone::Floating, date_only: true });
    }
    let (body, utc) = match value.strip_suffix('Z') {
        Some(b) => (b, true),
        None => (value, false),
    };
    let at = NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M%S").ok()?;
    let zone = if utc {
        Zone::Utc
    } else if let Some(tz) = tzid.and_then(|t| t.parse::<chrono_tz::Tz>().ok()) {
        Zone::Named(tz)
    } else {
        Zone::Floating
    };
    Some(Stamp { at, zone, date_only: false })
}

fn parse_duration(value: &str) -> Option<Duration> {
    let (negative, value) = match value.strip_prefix('-') {
        Some(v) => (true, v),
        None => (false, value.strip_prefix('+').unwrap_or(value)),
    };
    let value = value.strip_prefix('P')?;
    let mut total = Duration::zero();
    let mut number = String::new();
    let mut in_time = false;
    for c in value.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => number.push(c),
            unit => {
                let n: i64 = number.parse().ok()?;
                number.clear();
                total += match (unit, in_time) {
                    ('W', _) => Duration::weeks(n),
                    ('D', _) => Duration::days(n),
                    ('H', true) => Duration::hours(n),
                    ('M', true) => Duration::minutes(n),
                    ('S', true) => Duration::seconds(n),
                    _ => return None,
                };
            }
        }
    }
    Some(if negative { -total } else { total })
}

fn weekday(code: &str) -> Option<Weekday> {
    Some(match code {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    })
}

/// The nth (1-based, negative from the end) given weekday of a month.
fn nth_weekday(year: i32, month: u32, day: Weekday, n: i32) -> Option<NaiveDate> {
    if n > 0 {
        NaiveDate::from_weekday_of_month_opt(year, month, day, n as u8)
    } else {
        let next = if month == 12 { NaiveDate::from_ymd_opt(year + 1, 1, 1)? } else { NaiveDate::from_ymd_opt(year, month + 1, 1)? };
        let mut date = next.pred_opt()?;
        while date.weekday() != day {
            date = date.pred_opt()?;
        }
        let back = (-n - 1) as i64;
        let date = date - Duration::weeks(back);
        (date.month() == month).then_some(date)
    }
}

struct Rule {
    freq: String,
    interval: i64,
    count: Option<usize>,
    until: Option<Stamp>,
    by_day: Vec<(i32, Weekday)>,
}

fn parse_rule(value: &str) -> Option<Rule> {
    let mut rule = Rule { freq: String::new(), interval: 1, count: None, until: None, by_day: Vec::new() };
    for part in value.split(';') {
        let (key, val) = part.split_once('=')?;
        match key.to_ascii_uppercase().as_str() {
            "FREQ" => rule.freq = val.to_ascii_uppercase(),
            "INTERVAL" => rule.interval = val.parse().ok().filter(|&n| n > 0)?,
            "COUNT" => rule.count = val.parse().ok(),
            "UNTIL" => rule.until = parse_stamp(val, None, false),
            "BYDAY" => {
                for day in val.split(',') {
                    let split = day.len().checked_sub(2)?;
                    let (n, code) = day.split_at(split);
                    let n = if n.is_empty() { 0 } else { n.parse().ok()? };
                    rule.by_day.push((n, weekday(code)?));
                }
            }
            _ => {}
        }
    }
    (!rule.freq.is_empty()).then_some(rule)
}

/// Start times (in the event's own wall clock) of every occurrence that can touch the window.
fn occurrences(start: NaiveDateTime, rule: &Rule, window_end: NaiveDateTime) -> Vec<NaiveDateTime> {
    const LIMIT: usize = 200_000;
    let mut out = Vec::new();
    let mut emitted = 0usize;
    let time = start.time();
    let until = rule.until.map(|u| u.at);
    let mut push = |at: NaiveDateTime, out: &mut Vec<NaiveDateTime>| -> bool {
        if at < start {
            return true;
        }
        if until.is_some_and(|u| at > u) || rule.count.is_some_and(|c| emitted >= c) || at > window_end {
            return false;
        }
        emitted += 1;
        out.push(at);
        true
    };
    let mut step = 0i64;
    while step < LIMIT as i64 {
        let n = step * rule.interval;
        let keep_going = match rule.freq.as_str() {
            "DAILY" => push(start + Duration::days(n), &mut out),
            "WEEKLY" => {
                let week_start = start.date() - Duration::days(start.weekday().num_days_from_monday() as i64) + Duration::weeks(n);
                let days: Vec<Weekday> = if rule.by_day.is_empty() { vec![start.weekday()] } else { rule.by_day.iter().map(|d| d.1).collect() };
                let mut dates: Vec<NaiveDate> =
                    days.iter().map(|d| week_start + Duration::days(d.num_days_from_monday() as i64)).collect();
                dates.sort();
                dates.into_iter().all(|d| push(d.and_time(time), &mut out))
            }
            "MONTHLY" => {
                let months = start.month0() as i64 + n;
                let (year, month) = (start.year() + (months / 12) as i32, (months % 12) as u32 + 1);
                if rule.by_day.is_empty() {
                    match NaiveDate::from_ymd_opt(year, month, start.day()) {
                        Some(d) => push(d.and_time(time), &mut out),
                        None => true,
                    }
                } else {
                    let mut dates: Vec<NaiveDate> = rule
                        .by_day
                        .iter()
                        .flat_map(|&(nth, day)| {
                            if nth != 0 {
                                nth_weekday(year, month, day, nth).into_iter().collect::<Vec<_>>()
                            } else {
                                (1..=5).filter_map(|i| nth_weekday(year, month, day, i)).collect()
                            }
                        })
                        .collect();
                    dates.sort();
                    dates.into_iter().all(|d| push(d.and_time(time), &mut out))
                }
            }
            "YEARLY" => match NaiveDate::from_ymd_opt(start.year() + n as i32, start.month(), start.day()) {
                Some(d) => push(d.and_time(time), &mut out),
                None => true,
            },
            _ => {
                push(start, &mut out);
                false
            }
        };
        if !keep_going {
            break;
        }
        step += 1;
    }
    out
}

/// Events in the ICS text that overlap [from, to).
pub fn parse(text: &str, from: DateTime<Local>, to: DateTime<Local>) -> Vec<Event> {
    struct Raw {
        uid: String,
        start: Option<Stamp>,
        end: Option<Stamp>,
        duration: Option<Duration>,
        summary: String,
        rule: Option<Rule>,
        exdates: Vec<Stamp>,
        recurrence_id: Option<Stamp>,
        cancelled: bool,
    }
    let mut raws = Vec::new();
    let mut current: Option<Raw> = None;
    let mut depth = 0;
    for line in unfold(text) {
        let Some(p) = parse_property(&line) else { continue };
        match (p.name.as_str(), p.value.to_ascii_uppercase().as_str()) {
            ("BEGIN", "VEVENT") => {
                current = Some(Raw {
                    uid: String::new(),
                    start: None,
                    end: None,
                    duration: None,
                    summary: String::new(),
                    rule: None,
                    exdates: Vec::new(),
                    recurrence_id: None,
                    cancelled: false,
                });
                depth = 0;
                continue;
            }
            ("BEGIN", _) if current.is_some() => depth += 1,
            ("END", "VEVENT") => {
                raws.extend(current.take());
                continue;
            }
            ("END", _) if current.is_some() => depth -= 1,
            _ => {}
        }
        let Some(raw) = current.as_mut().filter(|_| depth == 0) else { continue };
        let date = p.param("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE"));
        match p.name.as_str() {
            "UID" => raw.uid = p.value.clone(),
            "SUMMARY" => raw.summary = unescape(&p.value),
            "DTSTART" => raw.start = parse_stamp(&p.value, p.param("TZID"), date),
            "DTEND" => raw.end = parse_stamp(&p.value, p.param("TZID"), date),
            "DURATION" => raw.duration = parse_duration(&p.value),
            "RRULE" => raw.rule = parse_rule(&p.value),
            "EXDATE" => raw.exdates.extend(p.value.split(',').filter_map(|v| parse_stamp(v, p.param("TZID"), date))),
            "RECURRENCE-ID" => raw.recurrence_id = parse_stamp(&p.value, p.param("TZID"), date),
            "STATUS" => raw.cancelled = p.value.eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }

    // Instances moved or cancelled by an override are left out of their series.
    let overridden: HashSet<(String, Option<DateTime<Local>>)> = raws
        .iter()
        .filter_map(|r| r.recurrence_id.map(|id| (r.uid.clone(), id.local(id.at))))
        .collect();

    let window_end = to.naive_local() + Duration::days(2);
    let mut events = Vec::new();
    for raw in &raws {
        let Some(start) = raw.start else { continue };
        if raw.cancelled {
            continue;
        }
        let length = match (raw.end, raw.duration) {
            (Some(end), _) => match (start.local(start.at), end.local(end.at)) {
                (Some(s), Some(e)) => e - s,
                _ => end.at - start.at,
            },
            (None, Some(d)) => d,
            (None, None) if start.date_only => Duration::days(1),
            _ => Duration::zero(),
        };
        let starts = match (&raw.rule, raw.recurrence_id) {
            (Some(rule), None) => occurrences(start.at, rule, window_end),
            _ => vec![start.at],
        };
        let excluded: HashSet<Option<DateTime<Local>>> = raw.exdates.iter().map(|e| e.local(e.at)).collect();
        for at in starts {
            let Some(begin) = start.local(at) else { continue };
            if raw.rule.is_some() && raw.recurrence_id.is_none() {
                if excluded.contains(&Some(begin)) || overridden.contains(&(raw.uid.clone(), Some(begin))) {
                    continue;
                }
                // Date-only EXDATEs on timed series.
                if raw.exdates.iter().any(|e| e.date_only && e.at.date() == at.date()) {
                    continue;
                }
            }
            let end = begin + length;
            if begin < to && (end > from || (length.is_zero() && begin >= from)) {
                events.push(Event {
                    start: begin,
                    end,
                    summary: if raw.summary.is_empty() { "Untitled".into() } else { raw.summary.clone() },
                });
            }
        }
    }
    events.sort_by_key(|e| e.start);
    events
}

pub async fn fetch(feeds: Vec<String>, from: DateTime<Local>, to: DateTime<Local>) -> Result<Vec<Event>, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let mut events = Vec::new();
    let mut errors = Vec::new();
    for feed in feeds.iter().map(|f| f.trim()).filter(|f| !f.is_empty()) {
        let text = if let Some(rest) = feed.strip_prefix("webcal://") {
            fetch_url(&client, &format!("https://{rest}")).await
        } else if feed.starts_with("https://") || feed.starts_with("http://") {
            fetch_url(&client, feed).await
        } else {
            let path = feed.strip_prefix("file://").unwrap_or(feed);
            let path = match path.strip_prefix("~/") {
                Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
                None => path.into(),
            };
            tokio::fs::read_to_string(path).await.map_err(|e| e.to_string())
        };
        match text {
            Ok(text) => events.extend(parse(&text, from, to)),
            Err(e) => errors.push(e),
        }
    }
    if events.is_empty() && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    events.sort_by_key(|e| e.start);
    Ok(events)
}

async fn fetch_url(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let response = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("{url}: {}", response.status()));
    }
    response.text().await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
    }

    #[test]
    fn single_all_day_and_weekly() {
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nSUMMARY:Stand\r\n  up\r\nDTSTART:20261202T090000\r\nDTEND:20261202T093000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:2\r\nSUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20261203\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:3\r\nSUMMARY:Weekly\r\nDTSTART:20261104T150000\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY;BYDAY=WE,TH\r\nEXDATE:20261203T150000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:4\r\nSUMMARY:Gone\r\nSTATUS:CANCELLED\r\nDTSTART:20261202T100000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let events = parse(ics, day(2026, 12, 2), day(2026, 12, 4));
        let names: Vec<&str> = events.iter().map(|e| e.summary.as_str()).collect();
        assert_eq!(names, vec!["Stand up", "Weekly", "Holiday"]);
        assert_eq!(events[2].end - events[2].start, Duration::days(1));
    }

    #[test]
    fn monthly_nth_weekday_and_count() {
        // First Wednesday of each month, 3 times from September 2026: Sep 2, Oct 7, Nov 4.
        let ics = "BEGIN:VEVENT\nUID:5\nSUMMARY:Review\nDTSTART:20260902T100000\nRRULE:FREQ=MONTHLY;BYDAY=1WE;COUNT=3\nEND:VEVENT\n";
        assert_eq!(parse(ics, day(2026, 11, 4), day(2026, 11, 5)).len(), 1);
        assert!(parse(ics, day(2026, 12, 2), day(2026, 12, 3)).is_empty());
        assert_eq!(parse_duration("P1DT2H"), Some(Duration::hours(26)));
    }
}
