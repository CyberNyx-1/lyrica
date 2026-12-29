//! Reading and writing lyrics: plain text, LRC and SRT.

use crate::model::Line;
use crate::safety;

#[derive(Default, Debug)]
pub struct Parsed {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub lines: Vec<Line>,
    /// False when the text had no times, so they still have to be set.
    pub timed: bool,
}

pub fn parse(text: &str, duration: f32) -> Parsed {
    // Rows are cut to size first: no real lyric is longer, and endless ones take endless time.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.lines().take(safety::MOST_LINES).map(|l| safety::clean(l, safety::LONGEST_ROW)).collect::<Vec<_>>().join("\n");
    if text.contains("-->") {
        return parse_srt(&text);
    }
    let lrc = parse_lrc(&text, duration);
    if lrc.timed {
        return lrc;
    }
    let mut lines: Vec<Line> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !is_section(l))
        .map(|l| Line { start: 0.0, end: 0.0, text: l.to_string() })
        .collect();
    spread(&mut lines, 0.0, duration);
    Parsed { lines, ..Default::default() }
}

/// "[Chorus]" and the like: a note about the song, not something that's sung.
fn is_section(l: &str) -> bool {
    l.starts_with('[') && l.ends_with(']')
}

/// Share the time between the lines by how long each one is.
pub fn spread(lines: &mut [Line], from: f32, to: f32) {
    if lines.is_empty() {
        return;
    }
    let intro = ((to - from) * 0.06).min(4.0);
    let (from, to) = (from + intro, to - intro * 0.5);
    let weight = |l: &Line| l.text.chars().count() as f32 + 12.0;
    let total: f32 = lines.iter().map(weight).sum();
    let mut t = from;
    for l in lines.iter_mut() {
        let d = (to - from).max(0.1) * weight(l) / total;
        l.start = t;
        l.end = t + d;
        t += d;
    }
}

/// "01:23.45", "1:23", "00:01:23,450" to seconds.
pub fn parse_time(s: &str) -> Option<f32> {
    let s = s.trim().replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut total = 0.0f32;
    for p in parts {
        let p = p.trim();
        if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return None;
        }
        total = total * 60.0 + p.parse::<f32>().ok()?;
    }
    Some(total)
}

pub fn format_time(t: f32) -> String {
    let c = (t.max(0.0) * 100.0).round() as u32;
    format!("{:02}:{:02}.{:02}", c / 6000, c / 100 % 60, c % 100)
}

fn parse_lrc(text: &str, duration: f32) -> Parsed {
    let mut out = Parsed::default();
    let mut offset = 0.0f32;
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = vec![];
        while let Some(end) = rest.strip_prefix('[').and_then(|r| r.find(']')) {
            let tag = &rest[1..end + 1];
            if let Some(t) = tag.contains(':').then(|| parse_time(tag)).flatten() {
                times.push(t);
            } else if let Some((k, v)) = tag.split_once(':') {
                let v = v.trim();
                match k.trim().to_ascii_lowercase().as_str() {
                    "ti" if !v.is_empty() => out.title = Some(v.into()),
                    "ar" if !v.is_empty() => out.artist = Some(v.into()),
                    // A positive offset shows the words earlier.
                    "offset" => offset = v.parse::<f32>().unwrap_or(0.0) / 1000.0,
                    _ => {}
                }
            } else {
                break;
            }
            rest = rest[end + 2..].trim_start();
        }
        let words = strip_word_times(rest);
        for t in times.into_iter().take(safety::MOST_LINES.saturating_sub(out.lines.len())) {
            out.lines.push(Line { start: t, end: 0.0, text: words.clone() });
        }
    }
    out.timed = !out.lines.is_empty();
    out.lines.iter_mut().for_each(|l| l.start = (l.start - offset).max(0.0));
    out.lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    // A line lasts until the next one; an empty line is how LRC marks a pause.
    for i in 0..out.lines.len() {
        let start = out.lines[i].start;
        out.lines[i].end = match out.lines.get(i + 1) {
            Some(n) => n.start,
            None if duration > start => (start + 5.0).min(duration),
            None => start + 5.0,
        };
    }
    out.lines.retain(|l| !l.text.is_empty() && l.end > l.start);
    out
}

/// Some LRC files time each word like "<00:12.00>word"; keep only the words.
fn strip_word_times(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        match rest[i..].find('>') {
            Some(j) if parse_time(&rest[i + 1..i + j]).is_some() => rest = &rest[i + j + 1..],
            _ => {
                out.push('<');
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_srt(text: &str) -> Parsed {
    let mut lines: Vec<Line> = vec![];
    let mut current: Option<Line> = None;
    for raw in text.lines() {
        let l = raw.trim();
        if let Some((a, b)) = l.split_once("-->") {
            lines.extend(current.take());
            let b = b.trim().split_whitespace().next().unwrap_or("");
            if let (Some(start), Some(end)) = (parse_time(a), parse_time(b)) {
                current = Some(Line { start, end, text: String::new() });
            }
        } else if l.is_empty() {
            lines.extend(current.take());
        } else if let Some(c) = &mut current {
            if !c.text.is_empty() {
                c.text.push('\n');
            }
            c.text.push_str(l);
        }
    }
    lines.extend(current);
    lines.retain(|l| !l.text.is_empty() && l.end > l.start);
    lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    Parsed { timed: !lines.is_empty(), lines, ..Default::default() }
}

pub fn to_lrc(title: &str, artist: &str, lines: &[Line]) -> String {
    let mut s = format!("[ti:{title}]\n[ar:{artist}]\n");
    for (i, l) in lines.iter().enumerate() {
        s += &format!("[{}]{}\n", format_time(l.start), l.text.replace('\n', " "));
        if lines.get(i + 1).map_or(true, |n| n.start - l.end > 0.05) {
            s += &format!("[{}]\n", format_time(l.end));
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lrc_with_tags_repeats_and_pauses() {
        let p = parse("[ti:A]\n[ar:B]\n[00:01.50]one <00:02.00>two\n[00:04.00]\n[00:06][00:10.25]again", 12.0);
        assert!(p.timed);
        assert_eq!((p.title.as_deref(), p.artist.as_deref()), (Some("A"), Some("B")));
        assert_eq!(p.lines.len(), 3);
        assert_eq!(p.lines[0], Line { start: 1.5, end: 4.0, text: "one two".into() });
        assert_eq!((p.lines[1].start, p.lines[1].end), (6.0, 10.25));
        assert_eq!(p.lines[2].end, 12.0);
    }

    #[test]
    fn reads_srt() {
        let p = parse("1\n00:00:01,000 --> 00:00:02,500\nhello\nthere\n\n2\n00:01:00,000 --> 00:01:01,000\nbye", 90.0);
        assert_eq!(p.lines[0], Line { start: 1.0, end: 2.5, text: "hello\nthere".into() });
        assert_eq!(p.lines[1].start, 60.0);
    }

    #[test]
    fn plain_text_is_spread_in_order_inside_the_song() {
        let p = parse("[Verse]\nfirst line\n\nsecond, a longer line\n", 60.0);
        assert!(!p.timed);
        assert_eq!(p.lines.len(), 2);
        assert!(p.lines[0].start >= 0.0 && p.lines[1].end <= 60.0);
        assert_eq!(p.lines[0].end, p.lines[1].start);
        assert!(p.lines[1].end - p.lines[1].start > p.lines[0].end - p.lines[0].start);
    }

    #[test]
    fn lrc_survives_a_round_trip() {
        let lines = vec![
            Line { start: 1.0, end: 2.0, text: "a".into() },
            Line { start: 3.0, end: 4.5, text: "b".into() },
        ];
        assert_eq!(parse(&to_lrc("t", "r", &lines), 10.0).lines, lines);
    }

    #[test]
    fn odd_input_is_safe() {
        for s in ["", "[", "[]", "[:]", "[é:ü]ö", "<", "--> -->", "[00:01", "[99:99.99]x", "é<ü>"] {
            parse(s, 0.0);
        }
    }
}
