//! Album information and first releases from MusicBrainz, covers from the Cover Art Archive.
//! Only the words of a search are sent: artist and album, or artist and title.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::Value;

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

/// The server asks for at most one request per second.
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

/// A busy server answers 503. Then the question is repeated up to five times,
/// each time after twice the pause (it asks for at least one second).
fn get(url: &str, query: &[(&str, &str)]) -> Result<Value> {
    let mut pause = 1;
    loop {
        wait_turn();
        let mut request = agent().get(url).header("Accept", "application/json");
        for (k, v) in query {
            request = request.query(k, v);
        }
        match request.call() {
            Ok(mut r) => return r.body_mut().read_json().map_err(|e| e.to_string()),
            Err(ureq::Error::StatusCode(503)) if pause <= 16 => {
                std::thread::sleep(Duration::from_secs(pause));
                pause *= 2;
            }
            Err(ureq::Error::StatusCode(503)) => {
                return Err(tr("Der Dienst ist gerade überlastet. Bitte später noch einmal versuchen.", "The service is busy. Please try again later.").into())
            }
            Err(e) => return Err(e.to_string()),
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

/// The year in which this song by this artist was first released, if the server knows one
/// before `known`. Asking only for earlier ones keeps the answers small; a busy server
/// refuses large ones first.
pub fn first_year(artist: &str, title: &str, known: Option<u32>) -> Result<Option<u32>> {
    let (title, artist) = (plain_title(title), main_artist(artist));
    if letters(&title).is_empty() || letters(&artist).is_empty() {
        return Ok(None);
    }
    let query = format!("recording:{} AND artist:{} AND status:official", quoted(&title), quoted(&artist));
    let mut best = None;
    let mut seen = Years::new();
    for _ in 0..6 {
        // Without any limit in time the server refused the question again and again.
        let until = best.or(known).map_or(2100, |y| y.saturating_sub(1));
        let query = format!("{query} AND firstreleasedate:[1880 TO {until}]");
        let v = get(&format!("{SERVER}/recording/"), &[("query", &query), ("limit", "25"), ("fmt", "json")])?;
        collect_years(&v, &artist, &title, &mut seen);
        let Some(y) = earliest(&seen).filter(|y| best.or(known).is_none_or(|b| *y < b)) else { break };
        best = Some(y);
        // The answer was complete, so there is nothing earlier.
        if v["count"].as_u64().unwrap_or(0) <= 25 {
            break;
        }
    }
    Ok(best)
}

/// The broad style of an artist, from the styles people voted for at the server.
pub fn genre(artist: &str) -> Result<Option<&'static str>> {
    let artist = main_artist(artist);
    if letters(&artist).is_empty() {
        return Ok(None);
    }
    let v = get(&format!("{SERVER}/artist/"), &[("query", &format!("artist:{}", quoted(&artist))), ("limit", "5"), ("fmt", "json")])?;
    Ok(artist_genre(&v, &artist))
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

fn artist_genre(v: &Value, artist: &str) -> Option<&'static str> {
    let wanted = letters(artist);
    let found = list(&v["artists"]).iter().find(|a| letters(&s(&a["name"])) == wanted || list(&a["aliases"]).iter().any(|x| letters(&s(&x["name"])) == wanted))?;
    let mut votes: BTreeMap<&'static str, i64> = BTreeMap::new();
    for t in list(&found["tags"]) {
        if let Some(g) = broad_genre(&s(&t["name"])) {
            *votes.entry(g).or_default() += t["count"].as_i64().unwrap_or(0);
        }
    }
    votes.into_iter().filter(|(_, n)| *n > 0).max_by_key(|(_, n)| *n).map(|(g, _)| g)
}

/// Letters and digits only, so that spelling and punctuation matter less.
fn letters(s: &str) -> String {
    let s = s.to_lowercase().replace('&', "and");
    let s = s.strip_prefix("the ").or_else(|| s.strip_suffix(", the")).unwrap_or(&s);
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The title without additions that do not make it another recording, such as "(Remastered 2009)".
/// "(Live)" and "(Remix)" stay, because those are different recordings.
fn plain_title(title: &str) -> String {
    const NOISE: &str = r"remaster(?:ed)?|mono|stereo|radio edit|single edit|(?:album|single|original|radio|\d+[^)\]]*) version|feat\.?|ft\.?|featuring|soundtrack|from the|from \W|aus dem|bonus track|explicit";
    static EXTRA: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)\s*(?:[(\[][^)\]]*\b(?:{NOISE})[^)\]]*[)\]]|\s-\s[^-]*\bremaster(?:ed)?\b.*$)")).expect("fixed pattern"));
    let short = EXTRA.replace_all(title, "").trim().to_string();
    if short.is_empty() { title.trim().to_string() } else { short }
}

/// The artist without guests: "A feat. B" gives A.
fn main_artist(artist: &str) -> String {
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

fn collect_years(v: &Value, artist: &str, title: &str, seen: &mut Years) {
    let (artist, title) = (letters(artist), letters(title));
    let year = |v: &Value| v.as_str()?.get(..4)?.parse::<u32>().ok().filter(|y| *y >= 1880);
    let matching = list(&v["recordings"])
        .iter()
        .filter(|r| letters(&plain_title(&s(&r["title"]))) == title)
        .filter(|r| {
            let names = list(&r["artist-credit"]);
            letters(&credit(&r["artist-credit"])) == artist || names.iter().any(|a| [&a["name"], &a["artist"]["name"]].iter().any(|n| letters(&s(n)) == artist))
        })
        // The title of a concert recording does not tell, only this remark.
        .filter(|r| !s(&r["disambiguation"]).to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == "live"));
    for r in matching {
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
        assert_eq!(artist_genre(&v, "Band"), Some("Rock"));
        assert_eq!(artist_genre(&v, "Niemand"), None);
    }

    /// Asks the real server, see below.
    #[test]
    #[ignore]
    fn live_genres() {
        let mut wrong = 0;
        for (artist, want) in [("ABBA", "Pop"), ("Queen", "Rock"), ("Bob Marley & The Wailers", "Reggae"), ("Metallica", "Metal")] {
            let g = genre(artist);
            let good = matches!(&g, Ok(Some(g)) if *g == want);
            println!("{} {artist}: {g:?}, expected {want}", if good { "ok   " } else { "WRONG" });
            wrong += u32::from(!good);
        }
        assert_eq!(wrong, 0);
    }

    /// Asks the real server, see below.
    #[test]
    #[ignore]
    fn live_first_years() {
        let mut wrong = 0;
        for (artist, title, known, years) in [
            ("Queen", "Bohemian Rhapsody (Remastered 2011)", Some(2011), Some(1975..=1975)),
            ("ABBA", "Dancing Queen", None, Some(1976..=1976)),
            ("Survivor", "Eye of the Tiger", None, Some(1982..=1982)),
            ("a-ha", "Take On Me", Some(2004), Some(1984..=1985)),
            ("The Beatles", "Hey Jude", Some(2000), Some(1968..=1968)),
            ("Céline Dion", "My Heart Will Go On", Some(1997), None),
            ("Gibtesnichtband", "Gibtesnichtlied", None, None),
        ] {
            let y = first_year(artist, title, known);
            let good = matches!((&y, &years), (Ok(None), None)) || matches!((&y, &years), (Ok(Some(y)), Some(r)) if r.contains(y));
            println!("{} {artist} – {title}: {y:?}, expected {years:?}", if good { "ok   " } else { "WRONG" });
            wrong += u32::from(!good);
        }
        assert_eq!(wrong, 0);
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
