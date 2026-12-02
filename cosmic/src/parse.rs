//! Small parsers shared by the tabs: lyrics, /proc stats, IMAP, GitHub links and Tilework.
//! Ports of `lyrics.js`, `statsParse.js`, `imapParse.js`, `links.js` and `tilework.js`.

use base64::Engine;

// ---------- lyrics ----------

#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub time: f64,
    pub text: String,
}

pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let mut stamps = Vec::new();
        let mut words = String::new();
        let mut rest = raw;
        while let Some(start) = rest.find('[') {
            words.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            match after.find(']').and_then(|end| parse_stamp(&after[..end]).map(|t| (t, end))) {
                Some((time, end)) => {
                    stamps.push(time);
                    rest = &after[end + 1..];
                }
                None => {
                    words.push('[');
                    rest = after;
                }
            }
        }
        words.push_str(rest);
        if stamps.is_empty() {
            continue;
        }
        let words = words.trim().to_string();
        for time in stamps {
            lines.push(LyricLine { time, text: words.clone() });
        }
    }
    lines.sort_by(|a, b| a.time.total_cmp(&b.time));
    lines
}

fn parse_stamp(stamp: &str) -> Option<f64> {
    let (minutes, seconds) = stamp.split_once(':')?;
    if minutes.is_empty() || !minutes.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (whole, frac) = seconds.split_once('.').unwrap_or((seconds, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || (seconds.contains('.') && (frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit())))
    {
        return None;
    }
    Some(minutes.parse::<f64>().ok()? * 60.0 + seconds.parse::<f64>().ok()?)
}

pub fn line_index_at(lines: &[LyricLine], seconds: f64) -> Option<usize> {
    let n = lines.partition_point(|l| l.time <= seconds);
    n.checked_sub(1)
}

// ---------- stats ----------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cpu {
    pub idle: u64,
    pub total: u64,
}

pub fn parse_cpu(proc_stat: &str) -> Cpu {
    let fields: Vec<u64> = proc_stat
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .skip(1)
        .map(|f| f.parse().unwrap_or(0))
        .collect();
    let get = |i: usize| fields.get(i).copied().unwrap_or(0);
    Cpu {
        idle: get(3) + get(4),
        total: fields.iter().take(8).sum(),
    }
}

pub fn cpu_percent(previous: Cpu, current: Cpu) -> u32 {
    let total = current.total.saturating_sub(previous.total);
    if total == 0 {
        return 0;
    }
    let idle = current.idle.saturating_sub(previous.idle);
    (100.0 * (1.0 - idle as f64 / total as f64)).round() as u32
}

pub struct Mem {
    pub total: u64,
    pub used: u64,
}

pub fn parse_mem(meminfo: &str) -> Mem {
    let value = |key: &str| -> u64 {
        meminfo
            .lines()
            .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix(':')))
            .and_then(|r| r.split_whitespace().next())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let total = value("MemTotal");
    Mem { total, used: total.saturating_sub(value("MemAvailable")) }
}

pub fn parse_net(net_dev: &str) -> (u64, u64) {
    const VIRTUAL: [&str; 8] = ["lo", "virbr", "docker", "veth", "br-", "tun", "tap", "wg"];
    let (mut rx, mut tx) = (0, 0);
    for line in net_dev.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        if VIRTUAL.iter().any(|p| iface.trim().starts_with(p)) {
            continue;
        }
        let fields: Vec<u64> = rest.split_whitespace().map(|f| f.parse().unwrap_or(0)).collect();
        rx += fields.first().copied().unwrap_or(0);
        tx += fields.get(8).copied().unwrap_or(0);
    }
    (rx, tx)
}

pub fn format_rate(bytes_per_second: f64) -> String {
    const UNITS: [&str; 4] = ["B/s", "KB/s", "MB/s", "GB/s"];
    let (mut value, mut unit) = (bytes_per_second, 0);
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if value >= 100.0 || unit == 0 {
        format!("{} {}", value.round() as u64, UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn format_gib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1024f64.powi(3))
}

// ---------- IMAP ----------

pub fn xoauth2(user: &str, token: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(format!("user={user}\x01auth=Bearer {token}\x01\x01"))
}

pub fn parse_search(lines: &[String]) -> Vec<u64> {
    lines
        .iter()
        .filter(|l| l.starts_with("* SEARCH"))
        .flat_map(|l| l.split(' ').skip(2))
        .filter_map(|s| s.parse().ok())
        .collect()
}

fn decode_word(charset: &str, encoding: &str, text: &str) -> Option<String> {
    let bytes = if encoding.eq_ignore_ascii_case("B") {
        base64::engine::general_purpose::STANDARD.decode(text).ok()?
    } else {
        let raw = text.as_bytes();
        let hex = |i: usize| -> Option<u8> {
            let pair = raw.get(i..i + 2)?;
            u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()
        };
        let mut out = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            match raw[i] {
                b'_' => out.push(b' '),
                b'=' => match hex(i + 1) {
                    Some(byte) => {
                        out.push(byte);
                        i += 2;
                    }
                    None => out.push(b'='),
                },
                byte => out.push(byte),
            }
            i += 1;
        }
        out
    };
    let label = charset.split('*').next().unwrap_or(charset);
    let encoding = encoding_rs::Encoding::for_label(label.as_bytes())?;
    Some(encoding.decode_without_bom_handling(&bytes).0.into_owned())
}

/// RFC 2047 encoded words; whitespace between adjacent words is dropped.
pub fn decode_header(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    let mut last_was_word = false;
    loop {
        let Some(start) = rest.find("=?") else {
            out.push_str(rest);
            break;
        };
        let (before, from) = rest.split_at(start);
        let parsed = (|| {
            let inner = &from[2..];
            let (charset, inner) = inner.split_once('?')?;
            let (enc, inner) = inner.split_once('?')?;
            if !(enc.eq_ignore_ascii_case("B") || enc.eq_ignore_ascii_case("Q")) || charset.is_empty() {
                return None;
            }
            let end = inner.find("?=")?;
            let text = &inner[..end];
            if text.contains('?') {
                return None;
            }
            let consumed = 2 + charset.len() + 1 + enc.len() + 1 + end + 2;
            Some((charset, enc, text, consumed))
        })();
        match parsed {
            Some((charset, enc, text, consumed)) => {
                if !(last_was_word && before.trim().is_empty()) {
                    out.push_str(before);
                }
                match decode_word(charset, enc, text) {
                    Some(decoded) => out.push_str(&decoded),
                    None => out.push_str(&from[..consumed]),
                }
                rest = &from[consumed..];
                last_was_word = true;
            }
            None => {
                out.push_str(before);
                out.push_str("=?");
                rest = &from[2..];
                last_was_word = false;
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct FetchedMessage {
    pub uid: u64,
    pub thread: Option<String>,
    pub subject: String,
    pub from: String,
}

fn number_after(meta: &str, key: &str) -> Option<String> {
    let at = meta.find(key)? + key.len();
    let digits: String = meta[at..].chars().take_while(|c| c.is_ascii_digit()).collect();
    (!digits.is_empty()).then_some(digits)
}

/// Untagged FETCH responses with X-GM-THRID, UID and a SUBJECT/FROM header literal.
pub fn parse_fetch(lines: &[String]) -> Vec<FetchedMessage> {
    struct Current {
        meta: String,
        headers: Vec<String>,
        in_headers: bool,
    }
    let is_fetch = |l: &str| {
        l.strip_prefix("* ")
            .and_then(|r| r.split_once(' '))
            .is_some_and(|(n, r)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && r.starts_with("FETCH "))
    };
    let mut messages: Vec<Current> = Vec::new();
    for line in lines {
        if is_fetch(line) {
            let literal = line.ends_with('}') && line.rfind('{').is_some_and(|i| line[i + 1..line.len() - 1].bytes().all(|b| b.is_ascii_digit()));
            messages.push(Current { meta: line.clone(), headers: Vec::new(), in_headers: literal });
        } else if let Some(current) = messages.last_mut() {
            if current.in_headers {
                if line.is_empty() {
                    current.in_headers = false;
                } else if line.starts_with(char::is_whitespace) && !current.headers.is_empty() {
                    let last = current.headers.last_mut().unwrap();
                    last.push(' ');
                    last.push_str(line.trim());
                } else {
                    current.headers.push(line.clone());
                }
            } else {
                current.meta.push(' ');
                current.meta.push_str(line);
            }
        }
    }
    messages
        .into_iter()
        .map(|m| {
            let field = |name: &str| {
                let prefix = format!("{name}:");
                m.headers
                    .iter()
                    .find(|h| h.to_lowercase().starts_with(&prefix))
                    .map(|h| decode_header(h[prefix.len()..].trim()))
                    .unwrap_or_default()
            };
            let mut from = field("from");
            if let Some(i) = from.rfind('<') {
                if from.ends_with('>') && i > 0 {
                    from = from[..i].trim_end().to_string();
                }
            }
            if from.len() >= 2 && from.starts_with('"') && from.ends_with('"') {
                from = from[1..from.len() - 1].to_string();
            }
            FetchedMessage {
                uid: number_after(&m.meta, "UID ").and_then(|u| u.parse().ok()).unwrap_or(0),
                thread: number_after(&m.meta, "X-GM-THRID ").and_then(|t| t.parse::<u64>().ok()).map(|t| format!("{t:x}")),
                subject: field("subject"),
                from,
            }
        })
        .collect()
}

// ---------- GitHub ----------

pub fn github_html_url(notification: &serde_json::Value) -> String {
    let api = notification["subject"]["url"].as_str().unwrap_or("");
    if let Some(rest) = api.strip_prefix("https://api.github.com/repos/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 4
            && parts.iter().all(|p| !p.is_empty())
            && ["pulls", "issues", "commits", "releases"].contains(&parts[2])
        {
            let kind = if parts[2] == "pulls" { "pull" } else { parts[2] };
            return format!("https://github.com/{}/{}/{kind}/{}", parts[0], parts[1], parts[3]);
        }
    }
    notification["repository"]["html_url"]
        .as_str()
        .unwrap_or("https://github.com/notifications")
        .to_string()
}

// ---------- Tilework ----------

/// Tilework (github.com/kaorii-ako/tilework) runs Claude Code in canvas tiles. Its tile ids match this.
pub fn is_tile_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The tile's name from Tilework's workspace.json text, or "" if it isn't there.
pub fn tile_title(workspace: &str, tile_id: &str) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(workspace) else { return String::new() };
    value["tiles"]
        .as_array()
        .and_then(|tiles| tiles.iter().find(|t| t["id"].as_str() == Some(tile_id)))
        .and_then(|t| t["title"].as_str())
        .map(|t| t.chars().take(80).collect())
        .unwrap_or_default()
}

/// The line Tilework's status file takes to bring a tile into view.
pub fn focus_line(tile_id: &str) -> String {
    // Same key order as the GNOME version; the id is JSON-escaped.
    format!("{{\"tile\":{},\"event\":\"Focus\"}}\n", serde_json::Value::from(tile_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn lyrics() {
        let lrc = parse_lrc("[ar:Someone]\n[00:12.50]first\n[00:05.00][01:00.00]chorus\nplain\n[00:20]third\r\n");
        assert_eq!(lrc.len(), 4);
        assert_eq!((lrc[0].time, lrc[0].text.as_str()), (5.0, "chorus"));
        assert_eq!(lrc.last().unwrap().time, 60.0);
        assert_eq!(line_index_at(&lrc, 4.0), None);
        assert_eq!(lrc[line_index_at(&lrc, 13.0).unwrap()].text, "first");
        assert_eq!(lrc[line_index_at(&lrc, 20.0).unwrap()].text, "third");
        assert_eq!(line_index_at(&[], 10.0), None);
    }

    #[test]
    fn stats() {
        let a = parse_cpu("cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 1 2 3");
        let b = parse_cpu("cpu  150 0 150 900 0 0 0 0 0 0\n");
        assert_eq!(cpu_percent(a, b), 50);
        assert_eq!(cpu_percent(a, a), 0);
        let mem = parse_mem("MemTotal:       32000000 kB\nMemFree: 1 kB\nMemAvailable:   24000000 kB\n");
        assert_eq!((mem.total, mem.used), (32000000 * 1024, 8000000 * 1024));
        let net = parse_net("Inter-|   Receive\n face |bytes    packets\n    lo: 999 1 0 0 0 0 0 0 999 1 0 0 0 0 0 0\nenp5s0: 1000 10 0 0 0 0 0 0 200 3 0 0 0 0 0 0\nwlp6s0: 500 10 0 0 0 0 0 0 100 3 0 0 0 0 0 0\nvirbr0: 7777 1 0 0 0 0 0 0 7777 1 0 0 0 0 0 0\n");
        assert_eq!(net, (1500, 300));
        assert_eq!(format_rate(512.0), "512 B/s");
        assert_eq!(format_rate(1536000.0), "1.5 MB/s");
        assert_eq!(format_rate(250000.0), "250 KB/s");
    }

    #[test]
    fn github_and_tilework() {
        use serde_json::json;
        assert_eq!(github_html_url(&json!({"subject": {"url": "https://api.github.com/repos/kaorii-ako/nublet/pulls/12"}})), "https://github.com/kaorii-ako/nublet/pull/12");
        assert_eq!(github_html_url(&json!({"subject": {"url": "https://api.github.com/repos/o/r/issues/3"}})), "https://github.com/o/r/issues/3");
        assert_eq!(github_html_url(&json!({"subject": {"url": null}, "repository": {"html_url": "https://github.com/o/r"}})), "https://github.com/o/r");
        assert_eq!(github_html_url(&json!({})), "https://github.com/notifications");

        let ws = r#"{"version":1,"tiles":[{"id":"tile-1","title":"Builder"},{"id":"tile-2"}]}"#;
        assert_eq!(tile_title(ws, "tile-1"), "Builder");
        assert_eq!(tile_title(ws, "tile-2"), "");
        assert_eq!(tile_title(ws, "nope"), "");
        assert_eq!(tile_title("{not json", "tile-1"), "");
        assert_eq!(tile_title("null", "tile-1"), "");
        assert_eq!(focus_line("tile-1"), "{\"tile\":\"tile-1\",\"event\":\"Focus\"}\n");
        assert!(is_tile_id("tile-1") && !is_tile_id("a\"b") && !is_tile_id(""));
    }

    #[test]
    fn imap() {
        assert_eq!(xoauth2("a@b.c", "T"), "dXNlcj1hQGIuYwFhdXRoPUJlYXJlciBUAQE=");
        assert_eq!(parse_search(&s(&["* SEARCH 3 17 42"])), vec![3, 17, 42]);
        assert!(parse_search(&s(&["* SEARCH"])).is_empty());
        assert_eq!(decode_header("=?UTF-8?B?w6l0w6k=?= =?utf-8?Q?_caf=C3=A9?= plain"), "été café plain");
        assert_eq!(decode_header("=?bogus-charset?B?eA==?="), "=?bogus-charset?B?eA==?=");
        let fetched = parse_fetch(&s(&[
            "* 1 FETCH (X-GM-THRID 1781234567890123456 UID 45 BODY[HEADER.FIELDS (SUBJECT FROM)] {60}",
            "Subject: Long subject",
            " folded here",
            "From: \"Bob B\" <bob@x.com>",
            "",
            ")",
            "* 2 FETCH (UID 46 BODY[HEADER.FIELDS (SUBJECT FROM)] {20}",
            "From: amy@x.com",
            "",
            " X-GM-THRID 255)",
        ]));
        assert_eq!(fetched.len(), 2);
        assert_eq!(fetched[0].uid, 45);
        assert_eq!(fetched[0].thread.as_deref(), Some("18b83766f0bcbac0"));
        assert_eq!(fetched[0].subject, "Long subject folded here");
        assert_eq!(fetched[0].from, "Bob B");
        assert_eq!(fetched[1].thread.as_deref(), Some("ff"));
        assert_eq!(fetched[1].subject, "");
        assert_eq!(fetched[1].from, "amy@x.com");
    }
}
