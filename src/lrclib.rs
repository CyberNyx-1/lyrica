//! Looking up lyrics on LRCLIB (https://lrclib.net), a free and open lyrics database.
//!
//! This is the only part of Lyrica that goes online. It only ever reads: `GET /api/get`
//! and `GET /api/search`. One thread sends one request at a time, so the window never waits.

use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::Context;
use serde::Deserialize;

pub const SERVER: &str = "https://lrclib.net";
/// The pause LRCLIB asks for between requests.
const GAP: Duration = Duration::from_millis(300);
/// How often a busy server is tried before giving up.
const TRIES: u32 = 4;
/// The biggest reply that is read, in bytes. A page of lyrics is a few thousand.
const MOST_REPLY: u64 = 4 * 1024 * 1024;
/// Longer waits than this are reported instead of sat out.
const PATIENCE: Duration = Duration::from_secs(120);

/// What is known about a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f32,
    /// Skip the exact match and list everything similar.
    pub browse: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    #[serde(default)]
    pub track_name: Option<String>,
    #[serde(default)]
    pub artist_name: Option<String>,
    #[serde(default)]
    pub album_name: Option<String>,
    #[serde(default)]
    pub duration: Option<f32>,
    #[serde(default)]
    pub instrumental: bool,
    #[serde(default)]
    pub plain_lyrics: Option<String>,
    #[serde(default)]
    pub synced_lyrics: Option<String>,
}

impl Record {
    /// Replies are text from strangers: names are cut to size and hidden characters go.
    fn tidy(mut self) -> Self {
        for name in [&mut self.track_name, &mut self.artist_name, &mut self.album_name] {
            *name = name.take().map(|n| crate::safety::clean_name(&n));
        }
        self.duration = self.duration.filter(|d| d.is_finite() && (0.0..=86_400.0).contains(d));
        self
    }

    pub fn synced(&self) -> Option<&str> {
        self.synced_lyrics.as_deref().filter(|s| !s.trim().is_empty())
    }

    /// The words to use: with times when there are any.
    pub fn words(&self) -> Option<&str> {
        self.synced().or(self.plain_lyrics.as_deref().filter(|s| !s.trim().is_empty()))
    }

    pub fn title(&self) -> &str {
        self.track_name.as_deref().unwrap_or("")
    }

    pub fn artist(&self) -> &str {
        self.artist_name.as_deref().unwrap_or("")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// The song itself.
    Match(Record),
    /// Songs like it, for the person to choose from.
    Similar(Vec<Record>),
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    Offline,
    /// LRCLIB asked for this many more seconds of rest.
    Busy(u64),
    Server(u16),
    /// Something newer was asked for meanwhile.
    Dropped,
}

pub enum Answer {
    /// Seconds until a busy server is tried again.
    Waiting(u64),
    Done(Result<Found, Problem>),
}

struct Ask {
    id: u64,
    query: Query,
    agent: String,
    ctx: Context,
}

/// The background worker.
pub struct Lookup {
    ask: Sender<Ask>,
    answers: Receiver<(u64, Answer)>,
    /// The newest request; anything older is dropped.
    latest: Arc<AtomicU64>,
    /// Replaces the usual name and contact, for tests against the real server.
    agent: Option<String>,
}

impl Lookup {
    pub fn new(server: &str, agent: Option<String>) -> Self {
        let (ask, asks) = channel::<Ask>();
        let (tell, answers) = channel();
        let latest = Arc::new(AtomicU64::new(0));
        let (newest, server) = (latest.clone(), server.to_string());
        std::thread::spawn(move || {
            let mut client = Client::new(server);
            while let Ok(a) = asks.recv() {
                let current = || newest.load(SeqCst) == a.id;
                let say = |answer| {
                    let _ = tell.send((a.id, answer));
                    a.ctx.request_repaint();
                };
                let result = client.look_up(&a.query, &a.agent, &current, &|secs| say(Answer::Waiting(secs)));
                say(Answer::Done(result));
            }
        });
        Lookup { ask, answers, latest, agent }
    }

    /// Starts looking; any earlier search is dropped.
    pub fn start(&self, query: Query, contact: &str, ctx: &Context) {
        let id = self.latest.fetch_add(1, SeqCst) + 1;
        let agent = self.agent.clone().unwrap_or_else(|| user_agent(contact));
        let _ = self.ask.send(Ask { id, query, agent, ctx: ctx.clone() });
    }

    pub fn stop(&self) {
        self.latest.fetch_add(1, SeqCst);
    }

    pub fn answer(&self) -> Option<Answer> {
        while let Ok((id, a)) = self.answers.try_recv() {
            if id == self.latest.load(SeqCst) {
                return Some(a);
            }
        }
        None
    }
}

pub fn user_agent(contact: &str) -> String {
    format!("Lyrica v{} ({contact})", env!("CARGO_PKG_VERSION"))
}

/// Tidies a link or email address, or says no to anything else.
pub fn contact(text: &str) -> Option<String> {
    let t = text.trim();
    let plain = !t.is_empty() && t.len() <= 200 && t.chars().all(|c| c.is_ascii_graphic() && !"()<>\"\\".contains(c));
    let host_ok = |h: &str| h.split('.').count() > 1 && h.split('.').all(|p| !p.is_empty());
    if !plain {
        return None;
    }
    if let Some(rest) = t.strip_prefix("https://").or(t.strip_prefix("http://")) {
        return host_ok(rest.split('/').next()?).then(|| t.to_string());
    }
    if let Some((name, host)) = t.split_once('@') {
        return (!name.is_empty() && !host.contains(['@', '/']) && host_ok(host)).then(|| t.to_string());
    }
    host_ok(t.split('/').next()?).then(|| format!("https://{t}"))
}

struct Client {
    server: String,
    http: ureq::Agent,
    /// No request may leave before this moment.
    rest_until: Instant,
}

impl Client {
    fn new(server: String) -> Self {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
        let http = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(server.starts_with("https:"))
            // Never follow a redirect: the contact goes to LRCLIB and nowhere else.
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(25)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .build()
            .into();
        Client { server, http, rest_until: Instant::now() }
    }

    fn look_up(&mut self, q: &Query, agent: &str, current: &dyn Fn() -> bool, waiting: &dyn Fn(u64)) -> Result<Found, Problem> {
        let (title, artist, album) = (q.title.trim(), q.artist.trim(), q.album.trim());
        if title.is_empty() {
            return Ok(Found::Nothing);
        }
        if !artist.is_empty() && !q.browse {
            let mut p = vec![("track_name", title.to_string()), ("artist_name", artist.to_string())];
            if !album.is_empty() {
                p.push(("album_name", album.to_string()));
            }
            // LRCLIB accepts lengths from a second to an hour.
            let secs = q.duration.round();
            if (1.0..=3600.0).contains(&secs) {
                p.push(("duration", format!("{secs:.0}")));
            }
            match self.get("/api/get", &p, agent, current, waiting)? {
                (200, body) => return serde_json::from_str::<Record>(&body).map(|r| Found::Match(r.tidy())).map_err(|_| Problem::Server(200)),
                // Not there, or a detail it doesn't accept: look for similar songs.
                (404 | 400, _) => {}
                (status, _) => return Err(Problem::Server(status)),
            }
        }
        let mut p = vec![("track_name", title.to_string())];
        if !artist.is_empty() {
            p.push(("artist_name", artist.to_string()));
        }
        match self.get("/api/search", &p, agent, current, waiting)? {
            (200, body) => {
                let all: Vec<Record> = serde_json::from_str(&body).map_err(|_| Problem::Server(200))?;
                let all: Vec<Record> = all.into_iter().take(50).map(Record::tidy).collect();
                Ok(if all.is_empty() { Found::Nothing } else { Found::Similar(all) })
            }
            (404, _) => Ok(Found::Nothing),
            (status, _) => Err(Problem::Server(status)),
        }
    }

    /// Sends one request, resting and retrying when the server asks for it.
    fn get(&mut self, path: &str, params: &[(&str, String)], agent: &str, current: &dyn Fn() -> bool, waiting: &dyn Fn(u64)) -> Result<(u16, String), Problem> {
        for attempt in 1.. {
            let left = self.rest_until.saturating_duration_since(Instant::now());
            if left > PATIENCE {
                return Err(Problem::Busy(left.as_secs() + 1));
            }
            if left > GAP {
                waiting(left.as_secs_f32().ceil() as u64);
            }
            // The rest is always taken in full; only the search waiting for it can be dropped.
            while Instant::now() < self.rest_until {
                if !current() {
                    return Err(Problem::Dropped);
                }
                std::thread::sleep(Duration::from_millis(40).min(self.rest_until.saturating_duration_since(Instant::now())));
            }
            if !current() {
                return Err(Problem::Dropped);
            }
            let mut request = self.http.get(format!("{}{path}", self.server)).header("User-Agent", agent).header("Accept", "application/json");
            for (k, v) in params {
                request = request.query(k, v);
            }
            let reply = request.call();
            self.rest_until = Instant::now() + GAP;
            let mut reply = reply.map_err(|_| Problem::Offline)?;
            let status = reply.status().as_u16();
            if status == 429 || status == 503 {
                let asked = reply.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(retry_after);
                // Without a time from the server, wait a little longer each round.
                let rest = asked.unwrap_or(Duration::from_secs(1 << attempt));
                // A bit extra, so many waiting apps don't all return at once.
                self.rest_until = Instant::now() + rest + rest.mul_f32(0.3 * chance());
                if attempt >= TRIES {
                    return Err(Problem::Busy(rest.as_secs().max(1)));
                }
                continue;
            }
            return match reply.body_mut().with_config().limit(MOST_REPLY).read_to_string() {
                Ok(body) => Ok((status, body)),
                Err(_) => Err(Problem::Offline),
            };
        }
        unreachable!()
    }
}

/// "12" or "Wed, 21 Oct 2026 07:28:00 GMT".
fn retry_after(v: &str) -> Option<Duration> {
    let v = v.trim();
    if let Ok(secs) = v.parse::<u64>() {
        return Some(Duration::from_secs(secs.min(86_400)));
    }
    let when = jiff::fmt::rfc2822::DateTimeParser::new().parse_timestamp(v).ok()?;
    let secs = (when.as_second() - jiff::Timestamp::now().as_second()).clamp(0, 86_400);
    Some(Duration::from_secs(secs as u64))
}

/// From 0 to 1, different each time.
fn chance() -> f32 {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    (n / 100 % 1000) as f32 / 1000.0
}

/// Artist and title from a file name such as "01. Artist - Title (Official Video)".
pub fn guess(stem: &str) -> (String, String) {
    let s = stem.replace('_', " ").replace(['–', '—'], "-");
    let mut s = s.trim();
    // A track number in front, but never a number that belongs to the name.
    let digits = s.chars().take_while(char::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        let rest = &s[digits..];
        let cut = [". ", ") ", " - ", "-"].iter().find_map(|m| rest.strip_prefix(m));
        let cut = cut.or(rest.strip_prefix(' ').filter(|_| s.starts_with('0')));
        s = cut.filter(|r| !r.trim().is_empty()).unwrap_or(s).trim();
    }
    let (artist, title) = s.split_once(" - ").unwrap_or(("", s));
    (artist.trim().into(), without_extras(title))
}

/// Drops endings like "(Official Video)" that video sites add.
fn without_extras(title: &str) -> String {
    const EXTRAS: [&str; 9] = ["official", "video", "audio", "lyric", "visualizer", "visualiser", "hd", "hq", "4k"];
    let mut t = title.trim();
    while let Some(open) = t.rfind(['(', '[']).filter(|_| t.ends_with([')', ']'])) {
        let inside = t[open + 1..t.len() - 1].to_lowercase();
        let extra = inside.split(|c: char| !c.is_alphanumeric()).any(|w| EXTRAS.iter().any(|e| w == *e || w == format!("{e}s")));
        if !extra || t[..open].trim().is_empty() {
            break;
        }
        t = t[..open].trim();
    }
    t.to_string()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Mutex;

    /// A request a pretend server received: the first line, its name and contact, and when.
    pub type Seen = Arc<Mutex<Vec<(String, String, Instant)>>>;

    /// A small server on this computer that answers with `reply(path)`: status, extra headers, body.
    pub fn pretend(reply: impl Fn(&str, usize) -> (u16, String, String) + Send + 'static) -> (String, Seen) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let seen: Seen = Default::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let Some(Ok(first)) = lines.next() else { continue };
                let mut agent = String::new();
                for l in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
                    if let Some((k, v)) = l.split_once(':') {
                        if k.eq_ignore_ascii_case("user-agent") {
                            agent = v.trim().into();
                        }
                    }
                }
                let count = log.lock().unwrap().len();
                log.lock().unwrap().push((first.clone(), agent, Instant::now()));
                let (status, headers, body) = reply(&first, count);
                let _ = write!(stream, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len());
            }
        });
        (address, seen)
    }

    pub const SONG: &str = r#"{"id":1,"trackName":"Paper Moon","artistName":"The Testers","albumName":"Tests","duration":27.5,"instrumental":false,"plainLyrics":"one\ntwo","syncedLyrics":"[00:02.00] one\n[00:04.00] \n[00:06.50] two\n[00:09.00] ","lyricsfile":"x"}"#;

    fn query() -> Query {
        Query { title: "Paper & Moon".into(), artist: "The Testers".into(), album: "A B".into(), duration: 27.5, browse: false }
    }

    fn run(server: &str, q: &Query) -> Result<Found, Problem> {
        Client::new(server.into()).look_up(q, &user_agent("https://example.com"), &|| true, &|_| {})
    }

    #[test]
    fn a_known_song_takes_one_request_with_name_and_contact() {
        let (server, seen) = pretend(|_, _| (200, String::new(), SONG.into()));
        let Ok(Found::Match(r)) = run(&server, &query()) else { panic!() };
        assert!(r.synced().unwrap().contains("[00:06.50] two"));
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        let line = &seen[0].0;
        assert!(line.starts_with("GET /api/get?track_name=Paper%20%26%20Moon") || line.starts_with("GET /api/get?track_name=Paper+%26+Moon"), "{line}");
        assert!(line.contains("artist_name=The") && line.contains("album_name=A") && line.contains("duration=28"), "{line}");
        assert_eq!(seen[0].1, format!("Lyrica v{} (https://example.com)", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn a_missing_song_or_unknown_artist_is_searched_for() {
        let (server, seen) = pretend(|l, _| if l.contains("/api/get") { (404, String::new(), "{}".into()) } else { (200, String::new(), format!("[{SONG}]")) });
        assert!(matches!(run(&server, &query()), Ok(Found::Similar(v)) if v.len() == 1));
        assert_eq!(seen.lock().unwrap().len(), 2);
        assert!(matches!(run(&server, &Query { artist: String::new(), ..query() }), Ok(Found::Similar(_))));
        let seen = seen.lock().unwrap();
        assert!(seen.len() == 3 && seen[2].0.contains("/api/search?track_name=") && !seen[2].0.contains("artist_name"));
        // Requests keep their distance.
        assert!(seen[1].2 - seen[0].2 >= Duration::from_millis(290));
    }

    #[test]
    fn nothing_found_and_odd_replies_are_told_apart() {
        let (server, _) = pretend(|l, _| if l.contains("/api/get") { (404, String::new(), "{}".into()) } else { (200, String::new(), "[]".into()) });
        assert_eq!(run(&server, &query()), Ok(Found::Nothing));
        let (server, _) = pretend(|_, _| (500, String::new(), "oops".into()));
        assert_eq!(run(&server, &query()), Err(Problem::Server(500)));
        let (server, _) = pretend(|_, _| (200, String::new(), "<html>".into()));
        assert_eq!(run(&server, &query()), Err(Problem::Server(200)));
    }

    #[test]
    fn a_busy_server_gets_the_rest_it_asks_for() {
        for status in [429, 503] {
            let (server, seen) = pretend(move |_, n| if n == 0 { (status, "Retry-After: 2\r\n".into(), String::new()) } else { (200, String::new(), SONG.into()) });
            let told = std::cell::Cell::new(0);
            let r = Client::new(server).look_up(&query(), "x", &|| true, &|s| told.set(s));
            assert!(matches!(r, Ok(Found::Match(_))));
            assert!((2..=3).contains(&told.get()));
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 2);
            let gap = seen[1].2 - seen[0].2;
            assert!(gap >= Duration::from_secs(2) && gap < Duration::from_secs(4), "{gap:?}");
        }
    }

    #[test]
    fn a_long_rest_is_reported_and_still_kept_by_the_next_search() {
        let (server, seen) = pretend(|_, _| (429, "Retry-After: 600\r\n".into(), String::new()));
        let mut c = Client::new(server);
        for _ in 0..2 {
            let r = c.look_up(&query(), "x", &|| true, &|_| {});
            assert!(matches!(r, Err(Problem::Busy(s)) if s >= 590), "{r:?}");
        }
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn no_internet_is_noticed() {
        // A name that can never exist, and a computer that refuses.
        for server in ["https://lyrics.invalid", "http://127.0.0.1:9"] {
            assert_eq!(run(server, &query()), Err(Problem::Offline));
        }
    }

    #[test]
    fn rest_times_and_contacts_are_read_carefully() {
        assert_eq!(retry_after(" 7 "), Some(Duration::from_secs(7)));
        let soon = jiff::fmt::rfc2822::DateTimePrinter::new().timestamp_to_string(&(jiff::Timestamp::now() + jiff::SignedDuration::from_secs(30))).unwrap();
        assert!((28..=30).contains(&retry_after(&soon).unwrap().as_secs()));
        assert_eq!(retry_after("soon"), None);
        assert_eq!(contact(" me@example.com ").as_deref(), Some("me@example.com"));
        assert_eq!(contact("example.com/me").as_deref(), Some("https://example.com/me"));
        assert_eq!(contact("https://example.com").as_deref(), Some("https://example.com"));
        for bad in ["", "me", "me@", "a b.com", "x@y@z.com", "https://", "a.com\r\nX: 1", "."] {
            assert_eq!(contact(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn file_names_give_a_good_guess() {
        for (name, artist, title) in [
            ("Zaviour - Don't Go", "Zaviour", "Don't Go"),
            ("01. Some Artist - Some Song (Official Video) [HD]", "Some Artist", "Some Song"),
            ("07 Some Artist – Song (Live)", "Some Artist", "Song (Live)"),
            ("99 Luftballons", "", "99 Luftballons"),
            ("some_song", "", "some song"),
            ("03 - Title", "", "Title"),
            ("Ünï - Cödé (Lyrics)", "Ünï", "Cödé"),
            ("(Official Video)", "", "(Official Video)"),
        ] {
            assert_eq!(guess(name), (artist.to_string(), title.to_string()), "{name}");
        }
    }

    /// Against the real LRCLIB; run on purpose with `cargo test live -- --ignored`.
    #[test]
    #[ignore]
    fn live_song_and_missing_song() {
        let mut c = Client::new(SERVER.into());
        let mut ask = |title: &str, artist: &str, album: &str, duration| {
            let q = Query { title: title.into(), artist: artist.into(), album: album.into(), duration, browse: false };
            c.look_up(&q, "lyrics-client-test/1.0", &|| true, &|s| println!("asked to wait {s} s"))
        };
        // The example from LRCLIB's own documentation.
        let Ok(Found::Match(r)) = ask("I Want to Live", "Borislav Slavov", "Baldur's Gate 3 (Original Game Soundtrack)", 233.0) else { panic!() };
        let p = crate::lyrics::parse(r.synced().unwrap(), 233.0);
        println!("real song: {} timed lines, first at {:.2} s", p.lines.len(), p.lines[0].start);
        assert!(p.timed && p.lines.len() > 10);
        let r = ask("Zqxv Nonexistent Melody 48151623", "Nobody Qwrtzp", "", 200.0);
        println!("missing song: {r:?}");
        assert_eq!(r, Ok(Found::Nothing));
        // Without an artist there is a list to pick from.
        let Ok(Found::Similar(v)) = ask("I Want to Live", "", "", 233.0) else { panic!() };
        println!("without an artist: {} matches", v.len());
    }
}
