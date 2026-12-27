//! Album information and first releases from MusicBrainz, covers from the Cover Art Archive.
//! Articles about songs come from Wikipedia.
//! Only the words of a search are sent: artist and album, or artist and title.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::Value;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::i18n::tr;

pub type Result<T> = std::result::Result<T, String>;

/// A general name on purpose: the servers need not know whose program is asking.
const AGENT: &str = concat!("music-tag-editor/", env!("CARGO_PKG_VERSION"));
const SERVER: &str = "https://musicbrainz.org/ws/2";
const COVERS: &str = "https://coverartarchive.org/release";
/// Largest cover that is loaded, in bytes.
const MAX_COVER: u64 = 20 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Release {
    pub id: String,
    pub score: u32,
    pub artist: String,
    pub title: String,
    pub date: String,
    pub country: String,
    pub label: String,
    pub tracks: u32,
    pub media: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub disc: u32,
    pub number: String,
    pub title: String,
    pub artist: String,
    pub composer: String,
    pub ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Album {
    pub release: Release,
    pub songs: Vec<Song>,
    /// Role and name.
    pub credits: Vec<(String, String)>,
}

/// The servers ask for at most about one request per second.
fn wait_turn() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = *last {
        std::thread::sleep(Duration::from_millis(1100).saturating_sub(t.elapsed()));
    }
    *last = Some(Instant::now());
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).user_agent(AGENT).build().into()
}

thread_local! {
    /// Set by the person to stop the work of this thread.
    static STOP: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
    /// Hears what is being asked.
    static TELL: RefCell<Option<Tell>> = const { RefCell::new(None) };
}

/// Gets a line for the person; `true` if it takes the place of the one before.
pub type Tell = Box<dyn Fn(String, bool)>;

pub fn tell_with(tell: Option<Tell>) {
    TELL.set(tell);
}

fn tell(line: String, instead: bool) {
    TELL.with_borrow(|t| {
        if let Some(t) = t {
            t(line, instead);
        }
    });
}

/// What a question is about, in the words of the person.
fn purpose(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("https://").and_then(|u| u.split_once(".wikipedia.org")) {
        return format!("Wikipedia ({}): {}", rest.0, tr("Artikel suchen", "looking for an article"));
    }
    let what = if url.contains("/recording/") {
        tr("Veröffentlichungen suchen", "looking for releases")
    } else if url.contains("/artist/") {
        tr("Musikrichtung des Künstlers suchen", "looking for the style of the artist")
    } else {
        tr("Album suchen", "looking for the album")
    };
    format!("MusicBrainz: {what}")
}

/// From now on questions asked in this thread end early if `stop` is set.
pub fn stop_with(stop: Arc<AtomicBool>) {
    STOP.set(Some(stop));
}

/// Waits; `false` means the person does not want the answer any more.
fn pause(time: Duration) -> bool {
    let end = Instant::now() + time;
    loop {
        if STOP.with_borrow(|s| s.as_ref().is_some_and(|s| s.load(Ordering::Relaxed))) {
            return false;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

/// How long to wait before each new try, in seconds. A busy server refuses at random, often four of five
/// questions, and asks for one second of patience; so many tries help more than long pauses.
const PAUSES: [u64; 20] = [1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5];

/// A busy server answers 503, or 429 if it was asked too often. Then the question is repeated.
fn get(url: &str, query: &[(&str, &str)]) -> Result<Value> {
    let mut pauses = PAUSES.into_iter();
    tell(purpose(url), false);
    loop {
        wait_turn();
        let mut request = agent().get(url).config().http_status_as_error(false).build().header("Accept", "application/json");
        for (k, v) in query {
            request = request.query(k, v);
        }
        let mut answer = request.call().map_err(|e| e.to_string())?;
        let status = answer.status().as_u16();
        let asked = answer.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        let problem = match status {
            200..=299 => {
                let v: Value = answer.body_mut().read_json().map_err(|e| e.to_string())?;
                // Wikipedia reports problems inside a regular answer.
                match v["error"]["code"].as_str() {
                    None => return Ok(v),
                    Some(code) => format!("{}: {code}", tr("Der Dienst meldet einen Fehler", "The service reports an error")),
                }
            }
            429 | 503 => tr("Der Dienst ist gerade überlastet. Bitte später noch einmal versuchen.", "The service is busy. Please try again later.").to_string(),
            _ => return Err(format!("{}: {status}", tr("Der Dienst meldet einen Fehler", "The service reports an error"))),
        };
        let Some(wait) = pauses.next() else { return Err(problem) };
        let (n, all) = (PAUSES.len() - pauses.len() + 1, PAUSES.len() + 1);
        let busy = tr("Dienst überlastet, Versuch # von", "service is busy, try # of").replace('#', &n.to_string());
        tell(format!("{} – {busy} {all}", purpose(url)), true);
        if !pause(Duration::from_secs(asked.unwrap_or(0).clamp(wait, 30))) {
            return Err(tr("Abgebrochen", "Cancelled").into());
        }
    }
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.trim().replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn search(artist: &str, album: &str, limit: u32, min_score: u32) -> Result<Vec<Release>> {
    let mut parts = Vec::new();
    if !artist.trim().is_empty() {
        parts.push(format!("artist:{}", quoted(artist)));
    }
    if !album.trim().is_empty() {
        parts.push(format!("release:{}", quoted(album)));
    }
    let v = get(&format!("{SERVER}/release/"), &[("query", &parts.join(" AND ")), ("limit", &limit.to_string()), ("fmt", "json")])?;
    Ok(parse_search(&v, min_score))
}

pub fn album(id: &str) -> Result<Album> {
    let inc = "labels+recordings+artist-credits+artist-rels+recording-rels+recording-level-rels+work-rels+work-level-rels";
    Ok(parse_album(&get(&format!("{SERVER}/release/{id}"), &[("inc", inc), ("fmt", "json")])?))
}

/// Asks for earlier and earlier releases until there are none. `each` sees every answer
/// and can stop the search.
fn look_back(artist: &str, title: &str, known: Option<u32>, mut each: impl FnMut(&Value) -> bool) -> Result<Option<u32>> {
    if letters(title).is_empty() || letters(artist).is_empty() {
        return Ok(None);
    }
    let query = song_query(artist, title);
    let mut best = None;
    let mut seen = Years::new();
    for _ in 0..6 {
        // Without any limit in time the server refused the question again and again.
        let until = best.or(known).map_or(2100, |y| y.saturating_sub(1));
        let query = format!("{query} AND firstreleasedate:[1880 TO {until}]");
        let v = get(&format!("{SERVER}/recording/"), &[("query", &query), ("limit", "25"), ("fmt", "json")])?;
        collect_years(&v, artist, title, &mut seen);
        if !each(&v) {
            break;
        }
        let Some(y) = earliest(&seen).filter(|y| best.or(known).is_none_or(|b| *y < b)) else { break };
        best = Some(y);
        // The answer was complete, so there is nothing earlier.
        if v["count"].as_u64().unwrap_or(0) <= 25 {
            break;
        }
    }
    Ok(best)
}

fn song_query(artist: &str, title: &str) -> String {
    format!("recording:{} AND artist:{} AND status:official", quoted(title), quoted(artist))
}

/// Something a song was released on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Appearance {
    pub title: String,
    /// Whose record it is; "Various Artists" for most samplers.
    pub artist: String,
    pub date: String,
    /// "Album", "Single" and so on, as the server calls it.
    pub(crate) kind: String,
    /// "Compilation", "Live" and so on.
    pub(crate) more: Vec<String>,
    /// Number on the record and how many there are.
    pub track: Option<(u64, u64)>,
    pub disc: u64,
    /// Address with the details.
    pub page: String,
}

impl Appearance {
    pub fn year(&self) -> &str {
        self.date.get(..4).unwrap_or_default()
    }

    pub fn is_sampler(&self) -> bool {
        self.artist == "Various Artists" || self.more.iter().any(|m| m == "Compilation" || m == "DJ-mix")
    }

    /// A regular album, for which songs are recorded.
    pub fn is_album(&self) -> bool {
        self.kind == "Album" && !self.is_sampler() && self.more.iter().all(|m| m == "Soundtrack")
    }

    pub fn kind(&self) -> String {
        if self.is_sampler() {
            return "Sampler".into();
        }
        let first = if self.kind == "Other" { "" } else { &self.kind };
        [first].into_iter().chain(self.more.iter().map(String::as_str)).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ")
    }
}

/// What a song was released on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Records {
    /// The oldest first.
    pub list: Vec<Appearance>,
    pub first: Option<u32>,
    /// The service gave up halfway, so there may be older ones.
    pub partial: bool,
}

/// Like `appearances`, but with as few questions as possible: if `now` is right, one is enough.
pub fn history(artist: &str, title: &str, now: Option<u32>, go_on: impl Fn() -> bool) -> Result<Records> {
    let (main, plain) = (main_artist(artist), plain_title(title));
    let mut hint = None;
    if let (Some(now), false, false) = (now, letters(&main).is_empty(), letters(&plain).is_empty()) {
        let query = format!("{} AND firstreleasedate:[1880 TO {now}]", song_query(&main, &plain));
        let v = get(&format!("{SERVER}/recording/"), &[("query", &query), ("limit", "25"), ("fmt", "json")])?;
        let r = all_until(&v, &main, &plain);
        if r.first.is_some() && !r.partial {
            return Ok(r);
        }
        hint = r.first;
    }
    appearances(artist, title, hint.as_slice(), go_on)
}

/// Everything in an answer; partial if the server knows more than it sent.
fn all_until(v: &Value, artist: &str, title: &str) -> Records {
    let (mut found, mut seen) = (HashMap::new(), Years::new());
    collect_appearances(v, artist, title, &mut found);
    collect_years(v, artist, title, &mut seen);
    let mut list: Vec<Appearance> = found.into_values().collect();
    by_age(&mut list);
    Records { list, first: earliest(&seen), partial: v["count"].as_u64().is_none_or(|n| n > 25) }
}

fn by_age(list: &mut [Appearance]) {
    list.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.title.cmp(&b.title)));
}

/// Collects what a song was released on. `hints` are years in which it may have come out, the best first.
pub fn appearances(artist: &str, title: &str, hints: &[u32], go_on: impl Fn() -> bool) -> Result<Records> {
    let (artist, title) = (main_artist(artist), plain_title(title));
    let mut found = HashMap::new();
    let first = first_records(&artist, &title, hints, &go_on, &mut found);
    if let (Err(e), true) = (&first, found.is_empty()) {
        return Err(e.clone());
    }
    let mut list: Vec<Appearance> = found.into_values().collect();
    by_age(&mut list);
    Ok(Records { list, partial: first.is_err(), first: first.unwrap_or_default() })
}

/// The year of the first release. On the way there, the records are collected.
fn first_records(artist: &str, title: &str, hints: &[u32], go_on: &impl Fn() -> bool, found: &mut HashMap<String, Appearance>) -> Result<Option<u32>> {
    if letters(title).is_empty() || letters(artist).is_empty() {
        return Ok(None);
    }
    // Questions about few years are answered even by a busy server. They also find single
    // and album of the first years, which can be missing among many samplers.
    let around = |year: u32, found: &mut HashMap<String, Appearance>| -> Result<Option<u32>> {
        let query = format!("{} AND firstreleasedate:[{year} TO {}]", song_query(artist, title), year + 1);
        let v = get(&format!("{SERVER}/recording/"), &[("query", &query), ("limit", "25"), ("fmt", "json")])?;
        collect_appearances(&v, artist, title, found);
        let mut seen = Years::new();
        collect_years(&v, artist, title, &mut seen);
        Ok(earliest(&seen))
    };
    // A hint can be wrong, then the search starts again without it.
    for hint in hints.iter().copied().map(Some).chain([None]) {
        let there = match hint {
            Some(y) => around(y, found)?,
            None => None,
        };
        if !go_on() {
            break;
        }
        let earlier = look_back(artist, title, there.or(hint), |v| {
            collect_appearances(v, artist, title, found);
            go_on()
        })?;
        if let Some(y) = earlier.filter(|_| go_on()) {
            around(y, found)?;
        }
        if let Some(y) = earlier.or(there) {
            return Ok(Some(y));
        }
    }
    Ok(None)
}

/// Every record once, with its earliest edition.
fn collect_appearances(v: &Value, artist: &str, title: &str, found: &mut HashMap<String, Appearance>) {
    for song in matching(v, artist, title) {
        for r in list(&song["releases"]).iter().filter(|r| matches!(r["status"].as_str(), None | Some("Official"))) {
            let dates = [&r["date"]].into_iter().chain(list(&r["release-events"]).iter().map(|e| &e["date"]));
            let Some(date) = dates.filter(|d| year(d).is_some()).map(s).min() else { continue };
            let group = &r["release-group"];
            let medium = &list(&r["media"]).first().unwrap_or(&Value::Null);
            let by = if r["artist-credit"].is_array() { &r["artist-credit"] } else { &song["artist-credit"] };
            let (what, id) = [("release-group", &group["id"]), ("release", &r["id"])].into_iter().map(|(w, i)| (w, s(i))).find(|(_, i)| !i.is_empty()).unwrap_or_default();
            let new = Appearance {
                page: format!("https://musicbrainz.org/{what}/{id}"),
                title: s(&r["title"]),
                artist: credit(by),
                date,
                kind: s(&group["primary-type"]),
                more: list(&group["secondary-types"]).iter().map(s).collect(),
                track: medium["track-offset"].as_u64().zip(medium["track-count"].as_u64()).map(|(n, all)| (n + 1, all)),
                disc: medium["position"].as_u64().unwrap_or(1),
            };
            match found.get(&id) {
                Some(old) if old.date <= new.date => {}
                _ => {
                    found.insert(id, new);
                }
            }
        }
    }
}

/// Artist and title of a known song that are written almost like these.
pub fn similar(artist: &str, title: &str) -> Result<Option<(String, String)>> {
    let (artist, title) = (main_artist(artist), plain_title(title));
    let (a, t) = (loose_words(&artist), loose_words(&title));
    if a.is_empty() || t.is_empty() {
        return Ok(None);
    }
    let query = format!("recording:({t}) AND artist:({a}) AND status:official AND firstreleasedate:[1880 TO 2100]");
    let v = get(&format!("{SERVER}/recording/"), &[("query", &query), ("limit", "25"), ("fmt", "json")])?;
    Ok(nearest(&v, &artist, &title))
}

/// All words must occur, each with a few wrong letters. Short words are left out, almost anything is like them.
fn loose_words(s: &str) -> String {
    let s = s.replace(['\'', '’', '`'], "");
    let words: Vec<&str> = s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let long = words.iter().any(|w| w.chars().count() > 2);
    words.iter().filter(|w| !long || w.chars().count() > 2).map(|w| format!("+{w}~")).collect::<Vec<_>>().join(" ")
}

/// The song with the most similar names, unless they are too different.
fn nearest(v: &Value, artist: &str, title: &str) -> Option<(String, String)> {
    const ENOUGH: f32 = 0.7;
    let mut best: Option<(f32, (String, String))> = None;
    for r in list(&v["recordings"]) {
        let name = plain_title(&s(&r["title"]));
        let same_title = likeness(&name, title);
        let credits = list(&r["artist-credit"]);
        for by in std::iter::once(credit(&r["artist-credit"])).chain(credits.iter().map(|a| s(&a["name"]))) {
            let same_artist = likeness(&by, artist);
            let all = same_artist + same_title;
            if same_artist.min(same_title) >= ENOUGH && best.as_ref().is_none_or(|b| b.0 < all) {
                best = Some((all, (by, name.clone())));
            }
        }
    }
    best.map(|b| b.1)
}

/// 1 for the same letters, 0 for nothing in common.
fn likeness(a: &str, b: &str) -> f32 {
    let [a, b] = [a, b].map(|x| letters(&unaccented(x)).chars().collect::<Vec<char>>());
    let longest = a.len().max(b.len());
    if longest == 0 {
        return 0.0;
    }
    // Number of letters to change, add or remove, computed line by line.
    let mut line: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = line[0];
        line[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let new = (corner + usize::from(x != y)).min(line[j] + 1).min(line[j + 1] + 1);
            corner = std::mem::replace(&mut line[j + 1], new);
        }
    }
    1.0 - line[b.len()] as f32 / longest as f32
}

/// An article about a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Article {
    pub title: String,
    pub text: String,
    pub url: String,
}

impl Article {
    /// The first year in the opening words, mostly that of the release.
    pub fn year(&self) -> Option<u32> {
        static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(?:19|20)\d\d\b").expect("fixed pattern"));
        let start: String = self.text.chars().take(600).collect();
        YEAR.find(&start)?.as_str().parse().ok()
    }
}

/// The article about a song in the given language ("de", "en"), if there is one.
pub fn article(artist: &str, title: &str, language: &str) -> Result<Option<Article>> {
    let artist = main_artist(artist);
    let title = bare_title(&artist, title);
    if letters(&title).is_empty() || letters(&artist).is_empty() {
        return Ok(None);
    }
    let server = format!("https://{language}.wikipedia.org/w/api.php");
    let words = format!("intitle:{} {artist}", quoted(&title));
    let common = [("action", "query"), ("format", "json"), ("formatversion", "2"), ("explaintext", "1")];
    let mut query = common.to_vec();
    query.extend([("generator", "search"), ("gsrsearch", &words), ("gsrlimit", "6"), ("prop", "extracts|info|pageprops"), ("ppprop", "disambiguation")]);
    query.extend([("exintro", "1"), ("exlimit", "max"), ("inprop", "url")]);
    let Some((id, mut found)) = best_article(&get(&server, &query)?, &artist, &title) else { return Ok(None) };
    let mut query = common.to_vec();
    query.extend([("pageids", id.as_str()), ("prop", "extracts")]);
    let whole = s(&list(&get(&server, &query)?["query"]["pages"]).first().unwrap_or(&Value::Null)["extract"]);
    if !whole.is_empty() {
        found.text = whole;
    }
    Ok(Some(found))
}

/// Songs share their names with albums and films, so the beginning of the text decides.
fn best_article(v: &Value, artist: &str, title: &str) -> Option<(String, Article)> {
    static SONG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\blied\b|song\b|\bsingle\b|ballade\b|\bballad\b|instrumental|hits?\b|musikstück|\bschlager\b|komposition\b|\btrack\b").expect("fixed pattern"));
    static OTHER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)album\b|kompilation|compilation|soundtrack|\bfilm|musical\b").expect("fixed pattern"));
    let title = letters(&unaccented(title));
    // One of several artists is enough: "A & B" is "A und B" elsewhere.
    let artists: Vec<String> = std::iter::once(artist).chain(artist.split(['&', ',', '/', '+'])).map(|a| letters(&unaccented(a))).filter(|a| a.chars().count() > 1).collect();
    let mut best: Option<(i32, String, Article)> = None;
    for p in list(&v["query"]["pages"]).iter().filter(|p| p["pageprops"]["disambiguation"].is_null()) {
        let (name, text) = (s(&p["title"]), s(&p["extract"]));
        let (short, remark) = name.split_once(" (").unwrap_or((&name, ""));
        let same = [short, name.as_str(), &without_brackets(&name)].iter().any(|n| letters(&unaccented(n)) == title);
        let all = letters(&unaccented(&format!("{name} {text}")));
        if !same || !artists.iter().any(|a| all.contains(a)) {
            continue;
        }
        let start: String = text.chars().take(200).collect();
        let place = |r: &Regex| r.find(&start).map(|m| m.start());
        let points = 4 * i32::from(SONG.is_match(remark)) - 4 * i32::from(OTHER.is_match(remark))
            + match (place(&SONG), place(&OTHER)) {
                (Some(a), Some(b)) if a > b => -1,
                (Some(_), _) => 2,
                (None, Some(_)) => -2,
                // Named like the song and about the artist.
                (None, None) => 1,
            };
        if points > 0 && best.as_ref().is_none_or(|b| b.0 < points) {
            best = Some((points, p["pageid"].to_string(), Article { title: name.clone(), text, url: s(&p["fullurl"]) }));
        }
    }
    best.map(|(_, id, a)| (id, a))
}

/// Address of a search page with these words.
pub fn address(start: &str, words: &str) -> String {
    let mut out = start.to_string();
    for b in words.trim().bytes() {
        match b {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'.' | b'_' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// Artist and title without additions, for a search on the web.
pub fn words(artist: &str, title: &str) -> String {
    format!("{} {}", main_artist(artist), plain_title(title)).trim().to_string()
}

/// The broad styles of an artist, from the styles people voted for at the server. The best first.
pub fn genres(artist: &str) -> Result<Vec<&'static str>> {
    let artist = main_artist(artist);
    if letters(&artist).is_empty() {
        return Ok(Vec::new());
    }
    let v = get(&format!("{SERVER}/artist/"), &[("query", &format!("artist:{}", quoted(&artist))), ("limit", "5"), ("fmt", "json")])?;
    Ok(artist_genres(&v, &artist))
}

/// Broad styles and what belongs to them. The first match counts, so "pop punk" is punk and "synth-pop" is pop.
const GENRES: [(&str, &str); 20] = [
    ("Hip-Hop", r"hip.?hop|\brap\b|\btrap\b"),
    ("Schlager", "schlager"),
    ("Metal", "metal"),
    ("Punk", "punk"),
    ("Disco", "disco"),
    ("Latin", r"latin|reggaeton|salsa|bossa|samba|bachata"),
    ("Reggae", r"reggae|\bska\b|dancehall"),
    ("Jazz", r"jazz|swing|bebop"),
    ("R&B", r"r&b|\brnb\b|rhythm and blues"),
    ("Soul", r"soul|motown"),
    ("Funk", "funk"),
    ("Blues", "blues"),
    ("Country", r"country|bluegrass|americana"),
    ("Soundtrack", r"soundtrack|film score|musical"),
    ("Classical", r"classical|baroque|opera|symphon"),
    ("Pop", "pop"),
    ("Electronic", r"electro|techno|house|trance|\bedm\b|\bdance\b|eurodance|ambient|drum and bass"),
    ("Folk", "folk"),
    ("Rock", r"rock|grunge|new wave|shoegaze"),
    ("World", r"\bworld\b|celtic"),
];

fn broad_genre(style: &str) -> Option<&'static str> {
    static ALL: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| GENRES.iter().map(|(name, r)| (*name, Regex::new(&format!("(?i){r}")).expect("fixed pattern"))).collect());
    // This one stands for a department of the server and is given to nearly everybody.
    if style == "classic pop and rock" {
        return None;
    }
    ALL.iter().find(|(_, r)| r.is_match(style)).map(|(name, _)| *name)
}

fn artist_genres(v: &Value, artist: &str) -> Vec<&'static str> {
    let wanted = letters(artist);
    let named = |a: &&Value| letters(&s(&a["name"])) == wanted || list(&a["aliases"]).iter().any(|x| letters(&s(&x["name"])) == wanted);
    let Some(found) = list(&v["artists"]).iter().find(named) else { return Vec::new() };
    let mut votes: BTreeMap<&'static str, i64> = BTreeMap::new();
    for t in list(&found["tags"]) {
        if let Some(g) = broad_genre(&s(&t["name"])) {
            *votes.entry(g).or_default() += t["count"].as_i64().unwrap_or(0);
        }
    }
    let mut votes: Vec<(&'static str, i64)> = votes.into_iter().filter(|(_, n)| *n > 0).collect();
    votes.sort_by_key(|v| -v.1);
    // Styles with far fewer votes than the first are chance.
    let most = votes.first().map_or(0, |v| v.1);
    votes.into_iter().take(3).filter(|v| v.1 * 3 >= most).map(|v| v.0).collect()
}

/// Letters and digits only, so that spelling and punctuation matter less.
pub fn letters(s: &str) -> String {
    let s = s.to_lowercase().replace('&', "and");
    let s = s.strip_prefix("the ").or_else(|| s.strip_suffix(", the")).unwrap_or(&s);
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The title without additions that do not make it another recording, such as "(Remastered 2009)".
/// "(Live)" and "(Remix)" stay, because those are different recordings.
pub fn plain_title(title: &str) -> String {
    const NOISE: &str = r"remaster(?:ed)?|mono|stereo|radio edit|single edit|(?:album|single|original|radio|\d+[^)\]]*) version|feat\.?|ft\.?|featuring|soundtrack|from the|from \W|aus dem|bonus track|explicit";
    static EXTRA: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)\s*(?:[(\[][^)\]]*\b(?:{NOISE})[^)\]]*[)\]]|\s-\s[^-]*\bremaster(?:ed)?\b.*$)")).expect("fixed pattern"));
    let short = EXTRA.replace_all(title, "").trim().to_string();
    if short.is_empty() { title.trim().to_string() } else { short }
}

/// The title as an article about the song would have it: without "(Live)", " - 2011 Mix" or the artist in front.
fn bare_title(artist: &str, title: &str) -> String {
    let title = plain_title(title);
    let title = match title.split_once(" - ") {
        Some((a, rest)) if letters(a) == letters(artist) => rest,
        Some((first, _)) => first,
        None => &title,
    };
    without_brackets(title)
}

/// Removes everything in brackets, unless nothing would be left.
fn without_brackets(s: &str) -> String {
    static BRACKETS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*(?:\([^)]*\)|\[[^\]]*\])\s*").expect("fixed pattern"));
    let short = BRACKETS.replace_all(s, " ").trim().to_string();
    if short.is_empty() { s.trim().to_string() } else { short }
}

/// "Beyoncé" and "Beyonce" are the same name.
fn unaccented(s: &str) -> String {
    let plain = |c: char| match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' | 'ø' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    };
    s.to_lowercase().chars().map(plain).collect()
}

/// The artist without guests: "A feat. B" gives A.
pub fn main_artist(artist: &str) -> String {
    static GUEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[\s(\[]+(?:feat\.?|ft\.?|featuring)\s.*$|;.*$").expect("fixed pattern"));
    GUEST.replace(artist, "").trim().to_string()
}

/// The years of all releases by recording, so that a recording found twice counts once.
type Years = HashMap<String, Vec<u32>>;

/// The first year, except when a single entry stands against many of the next year.
/// That is nearly always a wrong date, such as one sampler from "1996" before 200 from 1997.
fn earliest(seen: &Years) -> Option<u32> {
    let mut count: BTreeMap<u32, u32> = BTreeMap::new();
    seen.values().flatten().for_each(|y| *count.entry(*y).or_default() += 1);
    let years: Vec<(u32, u32)> = count.into_iter().collect();
    let lonely = |i: usize| years[i].1 == 1 && years.get(i + 1).is_some_and(|next| next.1 >= 10);
    (0..years.len()).find(|&i| !lonely(i)).map(|i| years[i].0)
}

fn year(v: &Value) -> Option<u32> {
    v.as_str()?.get(..4)?.parse().ok().filter(|y| *y >= 1880)
}

/// The studio recordings of this song by this artist in an answer.
fn matching<'a>(v: &'a Value, artist: &str, title: &str) -> impl Iterator<Item = &'a Value> {
    let (artist, title) = (letters(artist), letters(title));
    list(&v["recordings"])
        .iter()
        .filter(move |r| letters(&plain_title(&s(&r["title"]))) == title)
        .filter(move |r| {
            let names = list(&r["artist-credit"]);
            letters(&credit(&r["artist-credit"])) == artist || names.iter().any(|a| [&a["name"], &a["artist"]["name"]].iter().any(|n| letters(&s(n)) == artist))
        })
        // The title of a concert recording does not tell, only this remark.
        .filter(|r| !s(&r["disambiguation"]).to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == "live"))
}

fn collect_years(v: &Value, artist: &str, title: &str, seen: &mut Years) {
    for r in matching(v, artist, title) {
        let mut years: Vec<u32> = list(&r["releases"])
            .iter()
            .filter_map(|x| year(&x["date"]).into_iter().chain(list(&x["release-events"]).iter().filter_map(|e| year(&e["date"]))).min())
            .collect();
        let first = year(&r["first-release-date"]);
        years.extend(first.filter(|f| !years.contains(f)));
        seen.insert(s(&r["id"]), years);
    }
}

/// The front cover, if the archive has one.
pub fn cover(id: &str) -> Result<Option<Vec<u8>>> {
    match agent().get(format!("{COVERS}/{id}/front-500")).call() {
        Ok(mut r) => r.body_mut().with_config().limit(MAX_COVER).read_to_vec().map(Some).map_err(|e| e.to_string()),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Finds only computers on the internet. A link from elsewhere must not lead into the network at home.
#[derive(Debug, Default)]
struct Outside(DefaultResolver);

impl Resolver for Outside {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: NextTimeout) -> std::result::Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.0.resolve(uri, config, timeout)?;
        let mut good = self.empty();
        all.iter().filter(|a| is_outside(a.ip())).for_each(|a| good.push(*a));
        if good.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(good) }
    }
}

fn is_outside(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || a == 0 || a >= 224 || a == 100 && (64..128).contains(&b) || a == 192 && b == 0 || a == 198 && (b == 18 || b == 19))
        }
        IpAddr::V6(ip) => {
            // Public addresses begin with 2 or 3; two ranges among them can carry one of the old kind.
            let s = ip.segments();
            s[0] & 0xe000 == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && s[1] == 0)
        }
    }
}

/// Loads a picture from a link that somebody else has chosen.
pub fn picture(link: &str) -> Result<Vec<u8>> {
    let host = link.strip_prefix("https://").and_then(|l| l.split(['/', '?', '#']).next()).unwrap_or_default();
    tell(format!("{}: {host}", tr("Titelbild laden", "loading a cover")), false);
    let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).user_agent(AGENT).https_only(true).proxy(None).build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Outside::default());
    let mut answer = agent.get(link).call().map_err(|e| match e {
        ureq::Error::StatusCode(404) => tr("Dort gibt es kein Bild mehr.", "There is no picture any more.").to_string(),
        e => e.to_string(),
    })?;
    answer.body_mut().with_config().limit(MAX_COVER).read_to_vec().map_err(|e| e.to_string())
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], |a| a)
}

fn credit(v: &Value) -> String {
    list(v).iter().map(|a| s(&a["name"]) + &s(&a["joinphrase"])).collect()
}

fn parse_release(v: &Value) -> Release {
    let media: Vec<String> = list(&v["media"]).iter().map(|m| s(&m["format"])).filter(|m| !m.is_empty()).collect();
    Release {
        id: s(&v["id"]),
        score: v["score"].as_u64().or_else(|| v["score"].as_str()?.parse().ok()).unwrap_or(100) as u32,
        artist: credit(&v["artist-credit"]),
        title: s(&v["title"]),
        date: s(&v["date"]),
        country: s(&v["country"]),
        label: list(&v["label-info"]).iter().map(|l| s(&l["label"]["name"])).find(|l| !l.is_empty()).unwrap_or_default(),
        tracks: v["track-count"].as_u64().unwrap_or_else(|| list(&v["media"]).iter().filter_map(|m| m["track-count"].as_u64()).sum()) as u32,
        media: media.join(" + "),
    }
}

fn parse_search(v: &Value, min_score: u32) -> Vec<Release> {
    list(&v["releases"]).iter().map(parse_release).filter(|r| r.score >= min_score && !r.id.is_empty()).collect()
}

fn relations(v: &Value, out: &mut Vec<(String, String)>) {
    for r in list(&v["relations"]) {
        let name = s(&r["artist"]["name"]);
        if name.is_empty() {
            continue;
        }
        let details: Vec<String> = list(&r["attributes"]).iter().map(s).collect();
        let role = if details.is_empty() { s(&r["type"]) } else { details.join(", ") };
        if !out.contains(&(role.clone(), name.clone())) {
            out.push((role, name));
        }
    }
}

fn parse_album(v: &Value) -> Album {
    let mut a = Album { release: parse_release(v), ..Default::default() };
    relations(v, &mut a.credits);
    for (d, medium) in list(&v["media"]).iter().enumerate() {
        for t in list(&medium["tracks"]) {
            let rec = &t["recording"];
            relations(rec, &mut a.credits);
            let mut composers = Vec::new();
            for work in list(&rec["relations"]).iter().map(|r| &r["work"]) {
                for r in list(&work["relations"]) {
                    let name = s(&r["artist"]["name"]);
                    if matches!(r["type"].as_str(), Some("composer" | "writer")) && !name.is_empty() && !composers.contains(&name) {
                        composers.push(name);
                    }
                }
            }
            a.songs.push(Song {
                disc: medium["position"].as_u64().unwrap_or(d as u64 + 1) as u32,
                number: t["position"].as_u64().map(|n| n.to_string()).unwrap_or_else(|| s(&t["number"])),
                title: s(&t["title"]),
                artist: credit(&t["artist-credit"]),
                composer: composers.join(", "),
                ms: t["length"].as_u64().or_else(|| rec["length"].as_u64()).unwrap_or(0),
            });
        }
    }
    a.credits.sort();
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_are_understood() {
        let v = json!({"releases": [
            {"id": "x1", "score": 100, "title": "Album", "date": "1980-07-25", "country": "DE", "track-count": 10,
             "artist-credit": [{"name": "A", "joinphrase": " & "}, {"name": "B"}],
             "label-info": [{"label": {"name": "Firma"}}], "media": [{"format": "CD"}]},
            {"id": "x2", "score": 50, "title": "Anderes"}
        ]});
        let r = parse_search(&v, 80);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].artist.as_str(), r[0].label.as_str(), r[0].tracks), ("A & B", "Firma", 10));

        let v = json!({"id": "x1", "title": "Album", "artist-credit": [{"name": "A"}],
            "relations": [{"type": "producer", "artist": {"name": "P"}, "attributes": []}],
            "media": [{"position": 2, "tracks": [{"position": 3, "title": "Lied", "length": 61000, "artist-credit": [{"name": "C"}],
                "recording": {"relations": [{"type": "performance", "work": {"relations": [{"type": "composer", "artist": {"name": "K"}}]}}]}}]}]});
        let a = parse_album(&v);
        assert_eq!(a.songs, [Song { disc: 2, number: "3".into(), title: "Lied".into(), artist: "C".into(), composer: "K".into(), ms: 61000 }]);
        assert_eq!(a.credits, [("producer".to_string(), "P".to_string())]);
    }

    #[test]
    fn titles_and_artists_are_simplified() {
        for (title, plain) in [
            ("Heroes (2017 Remaster)", "Heroes"),
            ("Heroes - Remastered 2009", "Heroes"),
            ("Lied (feat. Gast)", "Lied"),
            ("My Heart Will Go On (From \"Titanic\")", "My Heart Will Go On"),
            ("(I Can't Get No) Satisfaction", "(I Can't Get No) Satisfaction"),
            ("Lied (Live)", "Lied (Live)"),
            ("Lied (Club Remix)", "Lied (Club Remix)"),
            ("Take On Me", "Take On Me"),
        ] {
            assert_eq!(plain_title(title), plain);
        }
        assert_eq!(main_artist("A feat. B"), "A");
        assert_eq!(main_artist("Simon & Garfunkel"), "Simon & Garfunkel");
        assert_eq!(letters("The Beatles"), letters("Beatles, The"));
        assert_eq!(letters("Don’t Stop"), letters("Don't Stop"));
    }

    #[test]
    fn earliest_release_of_the_same_song_counts() {
        let song = |title: &str, artist: &str, date: &str, remark: &str| json!({"id": format!("{title}{artist}{date}{remark}"), "title": title, "artist-credit": [{"name": artist}], "first-release-date": date, "disambiguation": remark});
        let v = json!({"recordings": [
            song("Lied", "Band", "2004-01-01", ""),
            song("Lied (remastered)", "The Band", "1987", ""),
            song("Lied", "Band", "1985-05", "live, 1984-01-01: Halle"),
            song("Lied (live)", "Band", "1984", ""),
            song("Lied", "Andere", "1970", ""),
            song("Lied zwei", "Band", "1971", ""),
            song("Lied", "Band", "", ""),
        ]});
        let years = |v: &Value, artist: &str| {
            let mut seen = Years::new();
            // The same answer twice must not count twice.
            collect_years(v, artist, "Lied", &mut seen);
            collect_years(v, artist, "Lied", &mut seen);
            earliest(&seen)
        };
        assert_eq!(years(&v, "Band"), Some(1987));
        assert_eq!(years(&v, "Niemand"), None);

        // One release with a wrong date, before many right ones or before few.
        let dated = |right: usize| {
            let mut releases = vec![json!({"release-events": [{"date": "1996"}]})];
            releases.extend((0..right).map(|_| json!({"date": "1997-11"})));
            json!({"recordings": [{"id": "x", "title": "Lied", "artist-credit": [{"name": "Band"}], "first-release-date": "1996", "releases": releases}]})
        };
        assert_eq!(years(&dated(40), "Band"), Some(1997));
        assert_eq!(years(&dated(3), "Band"), Some(1996));
    }

    #[test]
    fn records_are_told_apart() {
        let on = |group: &str, title: &str, date: &str, kind: &str, more: &[&str], by: &str| {
            json!({"id": title, "title": title, "date": date, "status": "Official", "artist-credit": [{"name": by}],
                "release-group": {"id": group, "primary-type": kind, "secondary-types": more}, "media": [{"position": 1, "track-count": 10, "track-offset": 2}]})
        };
        let mut no_status = on("b", "Bootleg", "1981", "Album", &[], "Band");
        no_status["status"] = json!("Bootleg");
        let v = json!({"recordings": [{"id": "x", "title": "Lied", "artist-credit": [{"name": "Band"}], "releases": [
            on("s", "Hits der 80er", "2004", "Album", &["Compilation"], "Various Artists"),
            on("a", "Platte (Neuauflage)", "1999", "Album", &[], "Band"),
            on("a", "Platte", "1982-06-08", "Album", &[], "Band"),
            on("l", "In der Halle", "1983", "Album", &["Live"], "Band"),
            on("e", "Lied", "1982-05", "Single", &[], "Band"),
            no_status,
        ]}]});
        let mut whole = v.clone();
        whole["count"] = json!(25);
        let r = all_until(&whole, "Band", "Lied");
        assert_eq!((r.first, r.partial, r.list[0].kind()), (Some(1981), false, "Single".to_string()));
        assert!(all_until(&v, "Band", "Lied").partial);
        let mut found = HashMap::new();
        collect_appearances(&v, "Band", "Lied", &mut found);
        let mut list: Vec<_> = found.into_values().map(|a| (a.date.clone(), a.title.clone(), a.kind(), a.is_album(), a.track)).collect();
        list.sort();
        let row = |d: &str, t: &str, k: &str, album| (d.to_string(), t.to_string(), k.to_string(), album, Some((3, 10)));
        assert_eq!(list, [
            row("1982-05", "Lied", "Single", false), row("1982-06-08", "Platte", "Album", true),
            row("1983", "In der Halle", "Album, Live", false), row("2004", "Hits der 80er", "Sampler", false),
        ]);
    }

    #[test]
    fn links_do_not_lead_into_the_network_at_home() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.178.1", "172.16.0.1", "169.254.169.254", "0.0.0.0", "100.64.0.1", "224.0.0.1", "::1", "fe80::1", "fd00::1", "::ffff:192.168.0.1", "2002:c0a8:1::1"] {
            assert!(!is_outside(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "207.241.224.2", "2620:0:862:ed1a::2:b"] {
            assert!(is_outside(ip.parse().unwrap()), "{ip}");
        }
        for link in ["http://example.org/a.jpg", "https://localhost/a.jpg", "https://127.0.0.1/a.jpg", "file:///etc/hosts", "https://[::1]/a.jpg"] {
            assert!(picture(link).is_err(), "{link}");
        }
    }

    #[test]
    fn waiting_ends_when_the_person_cancels() {
        assert!(pause(Duration::from_millis(1)));
        let stop = Arc::new(AtomicBool::new(false));
        stop_with(stop.clone());
        assert!(pause(Duration::from_millis(1)));
        stop.store(true, Ordering::Relaxed);
        let begin = Instant::now();
        assert!(!pause(Duration::from_secs(20)));
        assert!(begin.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn misspelt_names_are_recognised() {
        assert_eq!((likeness("Qeen", "Queen"), likeness("Beyoncé", "beyonce"), likeness("", "")), (0.8, 1.0, 0.0));
        assert!(likeness("Help", "Hello") < 0.7);
        assert_eq!(loose_words("Don't Stop (of) Me"), "+Dont~ +Stop~");
        assert_eq!(loose_words("U2"), "+U2~");
        let song = |t: &str, by: &str| json!({"title": t, "artist-credit": [{"name": by, "joinphrase": " & "}, {"name": "Gast"}]});
        let v = json!({"recordings": [song("Leid", "Bond"), song("Lied der Lieder (Remastered 2009)", "Band"), song("Anderes", "Bande")]});
        assert_eq!(nearest(&v, "Bande", "Lied der Leider"), Some(("Band".into(), "Lied der Lieder".into())));
        assert_eq!(nearest(&v, "Niemand", "Lied der Lieder"), None);
    }

    #[test]
    fn the_article_about_the_song_is_chosen() {
        let page = |id: u32, title: &str, text: &str| json!({"pageid": id, "title": title, "extract": text, "fullurl": "u"});
        let best = |pages: Vec<Value>, artist: &str, title: &str| best_article(&json!({"query": {"pages": pages}}), artist, title).map(|b| b.0);
        assert_eq!(best(vec![
            page(1, "Lied", "Lied erschien 1982 als drittes Album von Band."),
            page(2, "Lied (Lied)", "Lied ist ein Lied der Rockband Band."),
        ], "Band", "Lied"), Some("2".into()));
        // Another artist, another title, only the film.
        assert_eq!(best(vec![page(1, "Lied", "Lied ist ein Popsong von Andere.")], "Band", "Lied"), None);
        assert_eq!(best(vec![page(1, "Lied zwei", "Ein Popsong von Band.")], "Band", "Lied"), None);
        assert_eq!(best(vec![page(1, "Lied (Film)", "Lied ist ein Film über Band mit dem Song Lied.")], "Band", "Lied"), None);
        assert_eq!(best(vec![page(1, "Lied", "Lied ist ein Rocksong, der als Auskopplung aus dem Album X von Band erschien.")], "Band", "Lied"), Some("1".into()));
        // Not every article says "Lied"; names are written in different ways.
        assert_eq!(best(vec![page(1, "Lied", "Lied ist einer der bekanntesten Hits von Band.")], "Band", "Lied"), Some("1".into()));
        assert_eq!(best(vec![page(1, "(Mein) Lied", "Ein Popsong von Bänd und Andere.")], "Band & Andere", "Lied"), Some("1".into()));
        assert_eq!(best(vec![page(1, "Lied", "Lied erschien 1982 und stammt von Band.")], "Band", "Lied"), Some("1".into()));
        for title in ["Lied", "Lied (Live)", "Lied [Extended Mix]", "Lied - 2011 Mix", "Band - Lied", "(Mein) Lied"] {
            assert_eq!(bare_title("Band", title), "Lied");
        }
        assert_eq!(bare_title("Band", "(Lied)"), "(Lied)");
        assert_eq!(address("https://x/?q=", " Größe & Co "), "https://x/?q=Gr%C3%B6%C3%9Fe+%26+Co");
        let year = |t: &str| Article { text: t.into(), ..Default::default() }.year();
        assert_eq!((year("Das Lied erschien im Mai 1982, 2004 noch einmal."), year("Ein Lied, 19 Wochen auf Platz 1.")), (Some(1982), None));
        assert_eq!(words("A feat. B", "Lied (Remastered 2009)"), "A Lied");
    }

    #[test]
    fn styles_become_broad_genres() {
        for (style, genre) in [
            ("hip hop", Some("Hip-Hop")), ("pop rap", Some("Hip-Hop")), ("europop", Some("Pop")), ("synth-pop", Some("Pop")), ("pop punk", Some("Punk")),
            ("hard rock", Some("Rock")), ("italo-disco", Some("Disco")), ("reggaeton", Some("Latin")), ("deep house", Some("Electronic")),
            ("british", None), ("classic pop and rock", None), ("80s", None), ("alaska", None),
        ] {
            assert_eq!(broad_genre(style), genre, "{style}");
        }
        let v = json!({"artists": [
            {"name": "Andere", "tags": [{"name": "jazz", "count": 50}]},
            {"name": "The Band", "tags": [{"name": "rock", "count": 4}, {"name": "hard rock", "count": 3}, {"name": "pop", "count": 6}, {"name": "british", "count": 20}]}
        ]});
        assert_eq!(artist_genres(&v, "Band").first(), Some(&"Rock"));
        assert!(artist_genres(&v, "Niemand").is_empty());
        let v = serde_json::json!({"artists": [{"name": "Band", "tags": [{"name": "soul", "count": 4}, {"name": "disco", "count": 9}, {"name": "metal", "count": 1}, {"name": "pop", "count": 3}, {"name": "folk", "count": 3}]}]});
        assert_eq!(artist_genres(&v, "Band"), ["Disco", "Soul", "Folk"]);
    }

    /// Asks the real server, see below.
    #[test]
    #[ignore]
    fn live_genres() {
        let mut wrong = 0;
        for (artist, want) in [("ABBA", "Pop"), ("Queen", "Rock"), ("Bob Marley & The Wailers", "Reggae"), ("Metallica", "Metal")] {
            let g = genres(artist).map(|g| g.first().copied());
            let good = matches!(&g, Ok(Some(g)) if *g == want);
            println!("{} {artist}: {g:?}, expected {want}", if good { "ok   " } else { "WRONG" });
            wrong += u32::from(!good);
        }
        assert_eq!(wrong, 0);
    }

    /// A proposed cover arrives and becomes small, also by way of other addresses.
    #[test]
    #[ignore]
    fn live_picture() {
        let id = search("Survivor", "Eye of the Tiger", 1, 0).unwrap()[0].id.clone();
        let data = picture(&format!("{COVERS}/{id}/front-500")).unwrap();
        let p = crate::cover::prepare(data, 300).unwrap();
        println!("{} bytes", p.data.len());
        assert!(p.data.len() > 1000);
        assert!(picture("https://coverartarchive.org/release/00000000-0000-0000-0000-000000000000/front-500").is_err());
    }

    fn look_up(artist: &str, title: &str, year: u32, album: &str) {
        let a = article(artist, title, "de").unwrap().unwrap_or_else(|| panic!("no article about {title}"));
        println!("{}: {} letters, {:?}, {}", a.title, a.text.len(), a.year(), a.url);
        let hints: Vec<u32> = a.year().into_iter().collect();
        let Records { list, first, partial } = appearances(artist, title, &hints, || true).unwrap();
        println!("{title}: {} records, first {first:?}, partial {partial}", list.len());
        for x in list.iter().take(8) {
            println!("  {} {} [{}] {} {:?}", x.date, x.title, x.kind(), x.artist, x.track);
        }
        assert_eq!(list.iter().find(|x| x.is_album()).unwrap().title, album);
        assert!(partial || first == Some(year));
    }

    /// These ask the real servers, see below.
    #[test]
    #[ignore]
    fn live_song_survivor() {
        look_up("Survivor", "Eye of the Tiger", 1982, "Eye of the Tiger");
    }

    /// Articles only; pauses, because the server allows only a few questions in a row.
    #[test]
    #[ignore]
    fn live_articles() {
        let mut missing = Vec::new();
        for (artist, title) in [("Bryan Adams", "Summer of '69"), ("Bill Medley & Jennifer Warnes", "(I've Had) The Time of My Life"), ("Falco", "Rock Me Amadeus (Salieri Version)"),
            ("a-ha", "Take On Me - 2016 Remaster"), ("Udo Jurgens", "Griechischer Wein"), ("Simple Minds", "Don't You (Forget About Me) [Live]")] {
            let a = article(artist, title, "de");
            println!("{artist} - {title}: {:?}", a.as_ref().map(|a| a.as_ref().map(|a| (&a.title, a.year(), a.text.len()))));
            if !matches!(a, Ok(Some(_))) {
                missing.push(title);
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    #[ignore]
    fn live_song_toto() {
        look_up("Toto", "Africa", 1982, "Toto IV");
    }

    /// Asks the real servers. Run with `cargo test live -- --ignored`.
    #[test]
    #[ignore]
    fn live_search() {
        let found = search("Miles Davis", "Kind of Blue", 5, 80).unwrap();
        assert!(!found.is_empty());
        let a = album(&found[0].id).unwrap();
        println!("{} – {}: {} songs, first {:?}", a.release.artist, a.release.title, a.songs.len(), a.songs[0]);
        assert!(a.songs.len() >= 5 && a.songs[0].ms > 0);
        println!("cover: {:?}", cover(&found[0].id).map(|c| c.map(|c| c.len())));
    }
}
