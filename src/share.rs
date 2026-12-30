//! Songs handed to Claude and what comes back. The window writes `songs.json`, the server
//! (see `mcp.rs`) only adds lines to `ideas-….jsonl`; so neither gets in the other's way.
//! Ideas never change a song. They are shown, and the person takes them over or not.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::app::{App, Row};
use crate::check::{Check, Finding, State};
use crate::i18n::tr;
use crate::library::write_safely;
use crate::offers::{Offer, Original, ALBUM, COVER, FILM, GENRE};
use crate::quiz::{self, Fact};

const SONGS: &str = "songs.json";
/// How often the window looks for new ideas.
const LOOK: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Song {
    /// Never told to Claude.
    pub path: PathBuf,
    /// Claude may see it. Older songs stay in the list as long as their ideas are open.
    pub active: bool,
    pub artist: String,
    pub title: String,
    pub year: String,
    pub album: String,
    pub genre: String,
    pub film: String,
    pub has_cover: bool,
    pub verdict: String,
    /// Artist, title and year as the services have them, if different.
    pub proposals: [Option<String>; 3],
    /// Genres and films they propose.
    pub offers: [Vec<String>; 2],
    pub sources: Vec<(String, String)>,
    /// Text and source of the facts the song already has.
    pub facts: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Batch {
    /// Names the file with the ideas.
    pub id: String,
    pub language: String,
    /// The place in this list is the number Claude uses.
    pub songs: Vec<Song>,
    /// Ideas that were taken over or dropped, by their line.
    pub done: Vec<usize>,
}

/// Details that are not about right or wrong.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct More {
    pub genre: Option<String>,
    pub film: Option<String>,
    pub album: Option<Original>,
    /// The song has no album, the present one is to be emptied.
    pub no_album: bool,
}

impl More {
    pub fn is_empty(&self) -> bool {
        *self == More::default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Idea {
    /// All empty means that the present values are right.
    Details {
        song: usize,
        /// Artist, title and year.
        proposals: [Option<String>; 3],
        #[serde(default)]
        more: More,
        reason: String,
        source: String,
    },
    /// `image` is the address of the picture.
    Cover { song: usize, image: String, reason: String, source: String },
    Fact { song: usize, text: String, source: String },
}

impl Idea {
    pub fn song(&self) -> usize {
        match self {
            Idea::Details { song, .. } | Idea::Cover { song, .. } | Idea::Fact { song, .. } => *song,
        }
    }
}

pub fn folder() -> PathBuf {
    crate::settings::folder().join("claude")
}

pub fn load_batch(folder: &Path) -> Result<Option<Batch>, String> {
    match std::fs::read(folder.join(SONGS)) {
        Ok(t) => serde_json::from_slice(&t).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn ideas_file(folder: &Path, batch: &Batch) -> PathBuf {
    folder.join(format!("ideas-{}.jsonl", batch.id))
}

/// All complete lines; `None` stands for one that cannot be read, so that the numbers stay right.
pub fn load_ideas(folder: &Path, batch: &Batch) -> Result<Vec<Option<Idea>>, String> {
    let text = match std::fs::read(ideas_file(folder, batch)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let end = text.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
    Ok(text[..end].split_inclusive(|b| *b == b'\n').map(|l| serde_json::from_slice(l).ok()).collect())
}

pub fn add_idea(folder: &Path, batch: &Batch, idea: &Idea) -> Result<(), String> {
    let mut line = serde_json::to_vec(idea).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(ideas_file(folder, batch)).map_err(|e| e.to_string())?;
    // In one piece, because the window may be reading.
    f.write_all(&line).map_err(|e| e.to_string())
}

/// The window's side.
#[derive(Default)]
pub struct Share {
    /// `None` keeps everything in memory, for pictures and tests.
    folder: Option<PathBuf>,
    batch: Batch,
    ideas: Vec<Option<Idea>>,
    size: u64,
    looked: Option<Instant>,
}

impl Share {
    pub fn load(folder: Option<PathBuf>) -> Result<Self, String> {
        let batch = match &folder {
            Some(f) => load_batch(f)?.unwrap_or_default(),
            None => Batch::default(),
        };
        let mut s = Share { folder, batch, ..Default::default() };
        s.read()?;
        Ok(s)
    }

    fn save(&self) -> Result<(), String> {
        let Some(f) = &self.folder else { return Ok(()) };
        let text = serde_json::to_vec_pretty(&self.batch).map_err(|e| e.to_string())?;
        write_safely(&f.join(SONGS), &text).map_err(|e| e.to_string())
    }

    /// Reads new ideas and returns the number of the first one.
    fn read(&mut self) -> Result<usize, String> {
        let from = self.ideas.len();
        if let (Some(f), false) = (&self.folder, self.batch.id.is_empty()) {
            let size = std::fs::metadata(ideas_file(f, &self.batch)).map_or(0, |m| m.len());
            if size != self.size {
                let all = load_ideas(f, &self.batch)?;
                self.ideas.extend(all.into_iter().skip(from));
                self.size = size;
            }
        }
        Ok(from)
    }

    /// Songs Claude may see now.
    pub fn active(&self) -> usize {
        self.batch.songs.iter().filter(|s| s.active).count()
    }

    fn open(&self) -> impl Iterator<Item = (usize, &Song, &Idea)> {
        self.ideas.iter().enumerate().filter(|(n, _)| !self.batch.done.contains(n)).filter_map(|(n, i)| {
            let i = i.as_ref()?;
            Some((n, self.batch.songs.get(i.song())?, i))
        })
    }

    /// Facts for a song that wait for a decision, with their number.
    pub fn facts(&self, path: &Path) -> Vec<(usize, Fact)> {
        self.open()
            .filter(|(_, s, _)| s.path == path)
            .filter_map(|(n, _, i)| match i {
                Idea::Fact { text, source, .. } => Some((n, Fact { text: text.clone(), source: source.clone() })),
                Idea::Details { .. } | Idea::Cover { .. } => None,
            })
            .collect()
    }

    pub fn waiting_facts(&self) -> usize {
        self.open().filter(|(.., i)| matches!(i, Idea::Fact { .. })).count()
    }

    fn give(&mut self, songs: Vec<Song>, english: bool) -> Result<(), String> {
        self.read()?;
        self.batch.songs.iter_mut().for_each(|s| s.active = false);
        if self.batch.id.is_empty() || self.open().next().is_none() {
            self.forget()?;
            self.batch = Batch { id: quiz::new_id()?, ..Default::default() };
        }
        self.batch.language = if english { "English" } else { "German" }.into();
        for s in songs {
            match self.batch.songs.iter_mut().find(|o| o.path == s.path) {
                Some(old) => *old = s,
                None => self.batch.songs.push(s),
            }
        }
        self.save()
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.batch.songs.iter_mut().for_each(|s| s.active = false);
        if self.open().next().is_some() { self.save() } else { self.forget() }
    }

    /// Removes both files; they are made by this program and nothing in them is open any more.
    fn forget(&mut self) -> Result<(), String> {
        if let (Some(f), false) = (&self.folder, self.batch.id.is_empty()) {
            for p in [f.join(SONGS), ideas_file(f, &self.batch)] {
                match std::fs::remove_file(p) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                    _ => {}
                }
            }
        }
        *self = Share { folder: self.folder.take(), ..Default::default() };
        Ok(())
    }

    fn settle(&mut self, which: &[usize]) -> Result<(), String> {
        let new: Vec<usize> = which.iter().copied().filter(|n| !self.batch.done.contains(n)).collect();
        if new.is_empty() {
            return Ok(());
        }
        self.batch.done.extend(new);
        self.save()
    }

    pub fn moved(&mut self, from: &Path, to: &Path) -> Result<(), String> {
        let mut any = false;
        for s in self.batch.songs.iter_mut().filter(|s| s.path == from) {
            s.path = to.to_path_buf();
            any = true;
        }
        if any { self.save() } else { Ok(()) }
    }
}

impl Row {
    fn shared(&self) -> Song {
        let [artist, title, year] = self.check_values();
        let state = self.check_state();
        let answer = self.check.as_ref().and_then(|c| c.answer.as_ref().ok()).filter(|_| state != Some(State::Changed));
        Song {
            path: self.data.path.clone(),
            active: true,
            artist,
            title,
            year,
            album: self.values[crate::fields::ALBUM].clone(),
            genre: self.values[crate::fields::GENRE].clone(),
            film: self.values[crate::fields::FILM].clone(),
            has_cover: self.data.pictures > 0,
            offers: [GENRE, FILM].map(|w| self.offers(w).iter().map(Offer::text).collect()),
            verdict: state.map_or("not checked", State::key).into(),
            proposals: self.proposals().map(|p| p.into_iter().next()),
            sources: answer.map(|f| f.sources.clone()).unwrap_or_default().into_iter().chain(self.extra_sources().into_iter().cloned()).collect(),
            facts: quiz::facts(&self.user).into_iter().map(|f| (f.text, f.source)).collect(),
        }
    }

    fn hear_more(&mut self, proposals: &[Option<String>; 3], more: &More, reason: &str, source: &str) {
        let now = self.check_values();
        let better: [String; 2] = std::array::from_fn(|i| proposals[i].clone().unwrap_or_else(|| now[i].clone()));
        for (which, offer) in [(GENRE, more.genre.clone().map(Offer::Text)), (FILM, more.film.clone().map(Offer::Text)), (ALBUM, more.album.clone().map(Offer::Album)), (ALBUM, more.no_album.then_some(Offer::NoAlbum))] {
            if let Some(o) = offer {
                self.add_offer(which, o, better.clone(), (format!("Claude: {reason}"), source.to_string()));
            }
        }
    }

    fn hear_cover(&mut self, image: &str, reason: &str, source: &str) {
        let [artist, title, _] = self.check_values();
        let source = (format!("Claude: {reason}"), if source.is_empty() { image } else { source }.to_string());
        self.add_offer(COVER, Offer::Cover { link: image.into(), picture: None }, [artist, title], source);
    }

    /// Shows what Claude says about artist, title and year next to what the services say.
    fn hear(&mut self, proposals: &[Option<String>; 3], reason: &str, source: &str) {
        let now = self.check_values();
        let state = self.check_state();
        let old = self.check.take().filter(|_| !matches!(state, None | Some(State::Changed | State::Failed)));
        let mut kept = old.as_ref().and_then(|c| c.kept.clone());
        let mut f: Finding = old.and_then(|c| c.answer.ok()).unwrap_or_default();
        for (i, p) in proposals.iter().enumerate() {
            if p.as_ref().is_some_and(|p| *p != now[i]) {
                // What was proposed before stays as a second choice.
                let old = std::mem::replace(&mut f.proposals[i], p.clone());
                f.others[i].retain(|o| Some(o) != p.as_ref());
                f.others[i].splice(0..0, old.filter(|o| Some(o) != p.as_ref() && *o != now[i]));
                f.known = true;
                kept = None;
            }
        }
        let said = (format!("Claude: {reason}"), source.to_string());
        if !f.sources.contains(&said) {
            f.sources.push(said);
        }
        self.check = Some(Check { asked: now, answer: Ok(f), kept });
    }
}

impl App {
    /// Example answers for a picture of the window; nothing is stored or sent.
    pub fn show_example(&mut self) {
        let rows = self.active();
        self.share_songs(&rows);
        let source = String::from("https://de.wikipedia.org/wiki/Eye_of_the_Tiger_(Lied)");
        let reason = tr("Single von 1982, 2004 ist der Sampler", "single of 1982, 2004 is the sampler").to_string();
        let text = tr("Das Lied entstand für den Film „Rocky III“.", "The song was made for the film \"Rocky III\".").to_string();
        self.share.ideas = vec![
            Some(Idea::Details {
                song: 1,
                proposals: [None, None, Some("1982".into())],
                more: More { genre: Some("Rock".into()), film: Some("Rocky III".into()), album: Some(Original { title: "Eye of the Tiger".into(), year: "1982".into(), track: Some((1, 9)) }), no_album: false },
                reason,
                source: source.clone(),
            }),
            Some(Idea::Fact { song: 1, text, source }),
            Some(Idea::Details { song: 1, proposals: Default::default(), more: More { genre: Some("Rock, Filmmusik".into()), ..Default::default() }, reason: tr("Titellied des Films", "theme of the film").into(), source: String::new() }),
        ];
        // A picture of its own, so that nothing has to be loaded.
        let mut art = std::io::Cursor::new(Vec::new());
        let paint = |x: u32, y: u32| if (x as i32 - 100).pow(2) + (y as i32 - 100).pow(2) < 3600 { image::Rgb([240, 190, 60]) } else { image::Rgb([30, 60 + y as u8 / 2, 110]) };
        if image::RgbImage::from_fn(200, 200, paint).write_to(&mut art, image::ImageFormat::Png).is_ok() {
            let link = "https://example.org/cover.png".to_string();
            self.share.ideas.push(Some(Idea::Cover { song: 1, image: link.clone(), reason: tr("Titelbild der Single", "cover of the single").into(), source: String::new() }));
            self.show_ideas(0, None);
            let path = self.rows[rows[1]].data.path.clone();
            self.picture_loaded(path, &link, crate::cover::prepare(art.into_inner(), 1000));
        }
        self.open_check(&rows);
    }

    fn share_failed(&mut self, r: Result<(), String>) {
        if let Err(e) = r {
            self.note(format!("{}: {e}", tr("Austausch mit Claude nicht möglich", "Exchange with Claude is not possible")));
        }
    }

    pub fn share_songs(&mut self, rows: &[usize]) {
        let songs: Vec<Song> = rows.iter().map(|&i| self.rows[i].shared()).collect();
        let n = songs.len();
        let r = self.share.give(songs, self.s.english);
        if r.is_ok() {
            self.status = format!("{n} {}", tr("Lieder für Claude freigegeben", "songs handed to Claude"));
        }
        self.share_failed(r);
    }

    pub fn stop_sharing(&mut self) {
        let r = self.share.stop();
        self.share_failed(r);
    }

    pub fn song_moved(&mut self, from: &Path, to: &Path) {
        let r = self.share.moved(from, to);
        self.share_failed(r);
    }

    /// Looks for new ideas every now and then.
    pub fn listen(&mut self, ctx: &egui::Context) {
        if self.share.active() == 0 {
            return;
        }
        ctx.request_repaint_after(LOOK);
        if self.share.looked.is_some_and(|t| t.elapsed() < LOOK) {
            return;
        }
        self.share.looked = Some(Instant::now());
        match self.share.read() {
            Ok(from) => {
                let new = self.share.ideas.len() - from;
                if new > 0 {
                    self.show_ideas(from, None);
                    self.status = format!("{new} {}", tr("neue Rückmeldungen von Claude, siehe „Angaben suchen und prüfen“", "new answers from Claude, see \"Find and check details\""));
                }
            }
            Err(e) => self.share_failed(Err(e)),
        }
    }

    /// Puts open ideas from this number on into the rows, or only into the row of one song.
    pub fn show_ideas(&mut self, from: usize, only: Option<&Path>) {
        let ideas: Vec<(usize, PathBuf, Idea)> =
            self.share.open().filter(|(n, s, _)| *n >= from && only.is_none_or(|p| s.path == p)).map(|(n, s, i)| (n, s.path.clone(), i.clone())).collect();
        let mut settled = Vec::new();
        let mut any = false;
        for (n, path, idea) in ideas {
            let Some(row) = self.rows.iter_mut().find(|r| r.data.path == path) else { continue };
            let (proposals, more, reason, source) = match idea {
                Idea::Details { proposals, more, reason, source, .. } => (proposals, more, reason, source),
                Idea::Cover { image, reason, source, .. } => {
                    row.hear_cover(&image, &reason, &source);
                    any = true;
                    continue;
                }
                Idea::Fact { .. } => continue,
            };
            // A song that was not checked is not "unknown" because of a genre.
            if more.is_empty() || proposals.iter().any(Option::is_some) {
                row.hear(&proposals, &reason, &source);
            }
            row.hear_more(&proposals, &more, &reason, &source);
            any = true;
            let now = row.check_values();
            let same = proposals.iter().zip(&now).all(|(p, v)| p.as_ref().is_none_or(|p| p == v));
            if same && (more.is_empty() || [GENRE, FILM, ALBUM].iter().all(|&w| row.offers(w).is_empty())) {
                // Nothing to decide.
                settled.push(n);
            }
        }
        if any {
            self.show_checks();
        }
        let r = self.share.settle(&settled);
        self.share_failed(r);
    }

    /// The person has decided about the proposals for this row, unless something is still open.
    pub fn decided(&mut self, row: usize) {
        let r = &self.rows[row];
        let details = r.check_state() != Some(State::Doubt) && [GENRE, FILM, ALBUM].iter().all(|&w| r.offers(w).is_empty());
        let cover = r.offers(COVER).is_empty();
        let path = r.data.path.clone();
        let over = |i: &Idea| match i {
            Idea::Details { .. } => details,
            Idea::Cover { .. } => cover,
            Idea::Fact { .. } => false,
        };
        let done: Vec<usize> = self.share.open().filter(|(_, s, i)| s.path == path && over(i)).map(|(n, ..)| n).collect();
        let r = self.share.settle(&done);
        self.share_failed(r);
    }

    pub fn fact_decided(&mut self, n: usize) {
        let r = self.share.settle(&[n]);
        self.share_failed(r);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn folder(name: &str) -> PathBuf {
        let f = std::env::temp_dir().join(format!("consigliere-share-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&f);
        std::fs::create_dir_all(&f).unwrap();
        f
    }

    fn song(path: &str) -> Song {
        Song { path: path.into(), active: true, title: path.into(), ..Default::default() }
    }

    #[test]
    fn ideas_wait_until_they_are_decided() {
        let dir = folder("wait");
        let load = || Share::load(Some(dir.clone())).unwrap();
        let mut s = load();
        s.give(vec![song("a"), song("b")], false).unwrap();
        let fact = |song| Idea::Fact { song, text: "Text".into(), source: "https://x".into() };
        add_idea(&dir, &s.batch, &fact(1)).unwrap();
        std::fs::OpenOptions::new().append(true).open(ideas_file(&dir, &s.batch)).unwrap().write_all(b"kaputt\n{\"halb").unwrap();
        assert_eq!((s.read().unwrap(), s.ideas.len(), s.waiting_facts()), (0, 2, 1));
        // Another folder is handed over; the open idea and its number stay.
        s.give(vec![song("c")], false).unwrap();
        s.moved(Path::new("b"), Path::new("b2")).unwrap();
        let mut s = load();
        assert_eq!((s.active(), s.facts(Path::new("b2")).len(), s.facts(Path::new("c")).len()), (1, 1, 0));
        s.settle(&[0]).unwrap();
        assert_eq!(load().waiting_facts(), 0);
        s.stop().unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn from_handing_over_to_taking_over() {
        let (music, dir) = (crate::tags::tests::samples("shared").0, folder("whole"));
        let (ctx, mut a) = crate::app::tests::app_in(&music);
        a.share = Share::load(Some(dir.clone())).unwrap();
        a.share_songs(&[0, 1]);
        let line = |tool: &str, args: &str| format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{{\"name\":\"{tool}\",\"arguments\":{args}}}}}\n");
        let said = line("propose_details", r#"{"song":1,"artist":"Band","title":"Lied","year":1982,"reason":"x","source":"https://x"}"#) + &line("propose_fact", r#"{"song":1,"text":"Info","source":"https://x"}"#);
        crate::mcp::serve(&dir, said.as_bytes(), std::io::sink()).unwrap();
        a.listen(&ctx);
        let path = a.rows[1].data.path.clone();
        assert_eq!((a.rows[1].check_state(), a.unsaved(), a.share.facts(&path).len()), (Some(State::Doubt), 0, 1));
        (0..3).for_each(|f| a.rows[1].take_proposal(f, 0));
        a.decided(1);
        assert_eq!((a.rows[1].check_values(), a.unsaved()), (["Band".into(), "Lied".into(), "1982".into()], 1));
        a.fact_decided(a.share.facts(&path)[0].0);
        a.stop_sharing();
        assert_eq!((std::fs::read_dir(&dir).unwrap().count(), a.log.len()), (0, 0));
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(music).unwrap();
    }

    #[test]
    fn further_proposals_wait_for_a_decision_too() {
        let (music, dir) = (crate::tags::tests::samples("further").0, folder("further-ideas"));
        let (ctx, mut a) = crate::app::tests::app_in(&music);
        for (f, v) in [(crate::fields::ARTIST, "Band"), (crate::fields::TITLE, "Lied"), (crate::fields::GENRE, "Pop"), (crate::fields::FILM, ""), (crate::fields::ALBUM, "Hits"), (crate::fields::YEAR, "1982"), (crate::fields::ORIGINAL_YEAR, "")] {
            a.rows[1].values[f] = v.into();
        }
        a.share = Share::load(Some(dir.clone())).unwrap();
        a.share_songs(&[0, 1]);
        let idea = |more, a: &mut App| {
            add_idea(&dir, &a.share.batch, &Idea::Details { song: 1, proposals: Default::default(), more, reason: "x".into(), source: "https://x".into() }).unwrap();
            a.share.looked = None;
            a.listen(&ctx);
        };
        let album = Original { title: "Platte".into(), year: "1983".into(), track: None };
        idea(More { genre: Some("Rock, Pop".into()), film: Some("Film".into()), album: Some(album), no_album: false }, &mut a);
        add_idea(&dir, &a.share.batch, &Idea::Cover { song: 1, image: "https://x/a.jpg".into(), reason: "x".into(), source: String::new() }).unwrap();
        a.share.looked = None;
        a.listen(&ctx);
        let before = a.rows[1].values.clone();
        assert_eq!((a.rows[1].check_state(), a.rows[1].verdict(), a.rows[1].unseen_covers().next()), (None, Some(State::Offer), Some("https://x/a.jpg")));
        // After a new start everything is there again.
        a.rows[1].extras = Default::default();
        a.show_ideas(0, None);
        assert_eq!(a.rows[1].values, before);
        [GENRE, FILM].into_iter().for_each(|w| a.rows[1].take_offer(w, 0));
        a.decided(1);
        assert!(a.share.batch.done.is_empty(), "the album is still open");
        a.rows[1].take_offer(ALBUM, 0);
        a.decided(1);
        assert_eq!(a.share.batch.done, [0]);
        let v = [crate::fields::GENRE, crate::fields::FILM, crate::fields::ALBUM].map(|f| a.rows[1].values[f].as_str());
        assert_eq!((v, a.rows[1].year()), (["Rock, Pop", "Film", "Platte"], "1982"));
        let path = a.rows[1].data.path.clone();
        a.picture_loaded(path, "https://x/a.jpg", crate::cover::prepare(crate::cover::tests::png(9, 9), 100));
        a.rows[1].take_offer(COVER, 0);
        a.decided(1);
        assert_eq!((a.share.batch.done.len(), a.rows[1].pics.is_some(), a.rows[1].has_offers()), (2, true, false));
        // What is there already needs no decision; dropping is one.
        idea(More { film: Some("Film".into()), ..Default::default() }, &mut a);
        assert_eq!(a.share.batch.done.len(), 3);
        idea(More { film: Some("Anderer".into()), ..Default::default() }, &mut a);
        a.rows[1].declare_right();
        a.decided(1);
        assert_eq!((a.share.batch.done.len(), a.rows[1].values[crate::fields::FILM].as_str()), (4, "Film"));
        // A single needs no album; once it is gone, saying so again settles itself.
        for (open, album) in [(4, "Platte"), (6, "")] {
            assert_eq!(a.rows[1].values[crate::fields::ALBUM], album);
            idea(More { no_album: true, ..Default::default() }, &mut a);
            assert_eq!((a.share.batch.done.len(), a.rows[1].offers(ALBUM).len()), (open, usize::from(!album.is_empty())));
            a.rows[1].take_offer(ALBUM, 0);
            a.decided(1);
        }
        assert_eq!(a.rows[1].year(), "1982");
        a.stop_sharing();
        assert_eq!((std::fs::read_dir(&dir).unwrap().count(), a.log.len()), (0, 0));
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(music).unwrap();
    }

    #[test]
    fn answers_join_those_of_the_services() {
        let mut d = crate::vars::tests::sample();
        for (f, x) in [(crate::fields::ARTIST, "Band"), (crate::fields::TITLE, ""), (crate::fields::YEAR, "2004"), (crate::fields::ORIGINAL_YEAR, "")] {
            d.values[f] = x.into();
        }
        let mut r = Row::new(d);
        // A missing title can be proposed too.
        r.hear(&[None, Some("Lied".into()), None], "Dateiname", "");
        assert_eq!(r.check_state(), Some(State::Doubt));
        r.take_proposal(1, 0);
        assert_eq!(r.check_state(), Some(State::Fits));
        r.hear(&[Some("Band".into()), None, Some("1982".into())], "Single", "https://x");
        assert_eq!(r.proposals(), [vec![], vec![], vec!["1982".to_string()]]);
        // Another opinion stands next to it, also after hearing both again.
        for _ in 0..2 {
            r.hear(&[None, None, Some("1981".into())], "Album", "https://x");
            assert_eq!(r.proposals()[2], ["1981", "1982"]);
            r.hear(&[None, None, Some("1982".into())], "Single", "https://x");
            assert_eq!(r.proposals()[2], ["1982", "1981"]);
        }
        let mut other = Row::new(r.data.clone());
        (other.values, other.check) = (r.values.clone(), r.check.clone());
        other.take_proposal(2, 1);
        assert_eq!((other.year(), other.check_state(), other.proposals()[2].len()), ("1981", Some(State::Fits), 0));
        r.declare_right();
        assert_eq!(r.check_state(), Some(State::Fits));
        // Agreeing does not turn an unknown song into a known one.
        let mut r = Row::new(r.data);
        r.values[crate::fields::TITLE] = "Lied".into();
        r.check = Some(Check { asked: r.check_values(), answer: Ok(Finding::default()), kept: None });
        r.hear(&Default::default(), "stimmt", "");
        assert_eq!((r.check_state(), r.shared().sources.len(), r.shared().verdict.as_str()), (Some(State::Unknown), 1, "not found"));
    }
}
