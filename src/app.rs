//! The state of the program and everything it can do, apart from drawing.
//! Long work runs in a second thread and reports back through messages.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;

use crate::check::Check;
use crate::share::Share;
use crate::fields;
use crate::files::{self, Plan};
use crate::filter::{Filter, Rule};
use crate::i18n::tr;
use crate::library::{self, Library, View};
use crate::online::{self, Album, Release};
use crate::settings::{self, Column, Settings};
use crate::tags::{self, Changes, FileData, Pic, Sync, WriteSettings};
use crate::vars::{self, ForName, Source};
use crate::undo::Undo;
use crate::offers::{self, Extra};
use crate::{clip, convert, cover, dup, mask, quiz, text};

#[derive(Clone)]
pub enum PicChange {
    /// These pictures and no others.
    Replace(Vec<Pic>),
    /// Takes the place of pictures of the same kind; all others stay.
    Swap(Pic),
    Append(Pic),
}

impl PicChange {
    /// The pictures the file would have after this change.
    fn pictures(&self, file: &Path) -> Result<Vec<Pic>, String> {
        match self {
            PicChange::Replace(p) => Ok(p.clone()),
            PicChange::Swap(p) => {
                let mut all = tags::read_pictures(file)?;
                all.retain(|o| o.kind != p.kind);
                // Some players show the first picture, whatever its kind.
                all.insert(if p.kind == cover::FRONT { 0 } else { all.len() }, p.clone());
                Ok(all)
            }
            PicChange::Append(p) => {
                let mut all = tags::read_pictures(file)?;
                all.push(p.clone());
                Ok(all)
            }
        }
    }
}

/// A value chosen in the comparison of the tags.
#[derive(Clone, PartialEq, Debug)]
pub enum Pick {
    Field(usize),
    User(String),
}

pub struct Row {
    pub data: FileData,
    /// Chosen in the comparison; written to all tags, even if the list shows no change.
    pub picked: Vec<Pick>,
    pub values: Vec<String>,
    pub user: Vec<(String, String)>,
    pub pics: Option<PicChange>,
    /// A name typed by hand; it wins over the name format.
    pub name: Option<String>,
    pub skip: bool,
    pub counter: String,
    pub result: Option<Result<String, String>>,
    /// What the services say about artist, title and year.
    pub check: Option<Check>,
    /// Proposals for genre, film, album and cover.
    pub extras: [Option<Extra>; offers::COUNT],
}

impl Row {
    pub fn new(data: FileData) -> Self {
        Row { values: data.values.clone(), user: data.user.clone(), pics: None, name: None, skip: false, counter: String::new(), result: None, picked: Vec::new(), check: None, extras: Default::default(), data }
    }

    /// Pictures the song has or will have once it is saved.
    pub fn picture_count(&self) -> usize {
        let n = self.data.pictures;
        match &self.pics {
            None => n,
            Some(PicChange::Replace(p)) => p.len(),
            Some(PicChange::Swap(_)) => n.max(1),
            Some(PicChange::Append(_)) => n + 1,
        }
    }

    /// Returns whether anything is different now.
    fn set_values(&mut self, values: Vec<String>) -> bool {
        let new = self.values != values;
        if new {
            self.values = values;
            self.result = None;
        }
        new
    }

    pub fn tags_changed(&self) -> bool {
        self.pics.is_some() || !self.picked.is_empty() || self.values != self.data.values || self.user != self.data.user
    }

    /// The file was written in the meantime. What was changed on screen and not saved yet stays.
    fn take_file(&mut self, data: FileData) {
        for (i, v) in self.values.iter_mut().enumerate().filter(|(i, v)| **v == self.data.values[*i]) {
            v.clone_from(&data.values[i]);
        }
        if self.user == self.data.user {
            self.user.clone_from(&data.user);
        } else {
            let new: Vec<_> = data.user.iter().filter(|(k, _)| !self.data.user.iter().any(|(o, _)| o == k)).cloned().collect();
            self.user.extend(new);
        }
        self.data = data;
    }

    fn changes(&self) -> Result<Changes, String> {
        let mut user: Vec<(String, String)> =
            self.data.user.iter().filter(|(k, _)| !self.user.iter().any(|(n, _)| n.eq_ignore_ascii_case(k))).map(|(k, _)| (k.clone(), String::new())).collect();
        let picked = |k: &str| self.picked.iter().any(|p| matches!(p, Pick::User(x) if x.eq_ignore_ascii_case(k)));
        user.extend(self.user.iter().filter(|u| !self.data.user.contains(u) || picked(&u.0)).cloned());
        let pictures = match &self.pics {
            None => None,
            Some(c) => Some(c.pictures(&self.data.path)?),
        };
        Ok(Changes {
            fields: self.values.iter().enumerate().filter(|(i, v)| **v != self.data.values[*i] || self.picked.contains(&Pick::Field(*i))).map(|(i, v)| (i, v.clone())).collect(),
            user,
            pictures,
        })
    }

    /// Everything "Update" would change in this file.
    fn preview(&self, name: Option<&Path>, removes_old: bool) -> Vec<PreviewLine> {
        let mut lines = Vec::new();
        let mut add = |field: &str, old: &str, new: &str| {
            lines.push(PreviewLine { path: self.data.path.clone(), field: field.to_string(), old: old.to_string(), new: new.to_string() });
        };
        for (i, (old, new)) in self.data.values.iter().zip(&self.values).enumerate().filter(|(_, (a, b))| a != b) {
            add(fields::FIELDS[i].name(), old, new);
        }
        let value = |list: &[(String, String)], key: &str| list.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default();
        for (k, old) in &self.data.user {
            if value(&self.user, k) != *old {
                add(k, old, &value(&self.user, k));
            }
        }
        for (k, new) in self.user.iter().filter(|(k, _)| !self.data.user.iter().any(|(o, _)| o == k)) {
            add(k, "", new);
        }
        for p in &self.picked {
            let (name, old, new) = match p {
                Pick::Field(i) => (fields::FIELDS[*i].name(), self.data.values[*i].clone(), self.values[*i].clone()),
                Pick::User(k) => (k.as_str(), value(&self.data.user, k), value(&self.user, k)),
            };
            // Changed values are listed above.
            if old == new {
                add(name, tr("in den Tags verschieden", "differs between the tags"), &new);
            }
        }
        if let Some(p) = &self.pics {
            let new = match p {
                PicChange::Replace(p) if p.is_empty() => tr("alle entfernt", "all removed").to_string(),
                PicChange::Replace(p) => p.len().to_string(),
                PicChange::Swap(p) if p.kind == cover::FRONT => tr("neues Titelbild, andere Bilder bleiben", "new front cover, other pictures stay").into(),
                PicChange::Swap(_) => tr("neues Bild, Bilder anderer Art bleiben", "new picture, other kinds stay").into(),
                PicChange::Append(_) => tr("ein Bild mehr", "one more picture").into(),
            };
            add(tr("Bilder", "Pictures"), &self.data.pictures.to_string(), &new);
        }
        let old: Vec<&str> = [0, 4].into_iter().filter(|&n| self.data.tags[n]).map(|n| tags::TAG_NAMES[n]).collect();
        if removes_old && self.tags_changed() && self.data.kind.is_id3() && !old.is_empty() {
            add(tr("Alte Tags", "Old tags"), &old.join(", "), tr("entfernt, Inhalt wird übernommen", "removed, their content is kept"));
        }
        if let Some(n) = name {
            let base = self.data.path.parent().unwrap_or(Path::new(""));
            let short = |p: &Path| p.strip_prefix(base).unwrap_or(p).to_string_lossy().into_owned();
            add(tr("Dateiname", "Filename"), &short(&self.data.path), &short(n));
        }
        lines
    }

    /// The field with the year for an excerpt: the original year counts, if the song has one.
    pub fn year_field(&self) -> usize {
        let f = fields::ORIGINAL_YEAR;
        if self.values[f].is_empty() && self.data.values[f].is_empty() { fields::YEAR } else { f }
    }

    pub fn year(&self) -> &str {
        clip::year(&self.values[self.year_field()]).unwrap_or_default()
    }

    /// No genre, or one that says nothing.
    pub fn genre_missing(&self) -> bool {
        matches!(self.values[fields::GENRE].trim().to_lowercase().as_str(), "" | "other" | "unknown" | "sonstige" | "sonstiges" | "unbekannt")
    }

    /// Uses this year for the quiz, whatever was there before. The date of the album stays in "Year".
    pub fn take_year(&mut self, year: &str) {
        let empty = self.values[fields::YEAR].trim().is_empty() && self.year_field() == fields::YEAR;
        self.values[if empty { fields::YEAR } else { fields::ORIGINAL_YEAR }] = year.to_string();
        self.result = None;
    }

    /// Replaces the details of a sampler by those of the record the song comes from.
    pub fn take_record(&mut self, a: &online::Appearance) {
        self.values[fields::ALBUM] = a.title.clone();
        self.values[fields::YEAR] = a.year().to_string();
        let later = clip::year(&self.values[fields::ORIGINAL_YEAR]).is_some_and(|y| y > a.year());
        if later {
            self.values[fields::ORIGINAL_YEAR] = a.year().to_string();
        }
        // These would still belong to the sampler. Empty fields stay empty.
        let track = a.track.map(|(n, all)| if all == 0 { n.to_string() } else { format!("{n}/{all}") }).unwrap_or_default();
        for (f, v) in [(fields::TRACK, track), (fields::DISC, a.disc.to_string()), (fields::ALBUM_ARTIST, a.artist.clone())] {
            if !self.values[f].is_empty() {
                self.values[f] = v;
            }
        }
        self.result = None;
    }
}

pub fn source<'a>(row: &'a Row, s: &'a Settings) -> Source<'a> {
    Source { data: &row.data, values: &row.values, user: &row.user, counter: &row.counter, split: &s.split, case: &s.case }
}

fn plain_source<'a>(f: &'a FileData, s: &'a Settings) -> Source<'a> {
    Source { data: f, values: &f.values, user: &f.user, counter: "", split: &s.split, case: &s.case }
}

/// The path a row would get. `None` if the format yields nothing usable.
pub fn new_path(row: &Row, s: &Settings) -> Option<PathBuf> {
    let name = match &row.name {
        Some(n) => text::clean_name(n, &s.illegal),
        None => vars::expand(&s.rename_format, &source(row, s), Some(&ForName { illegal: &s.illegal, pad: &s.pad_name })),
    };
    if !name.chars().any(char::is_alphanumeric) {
        return None;
    }
    files::renamed_path(&row.data.path, &name, s.lower_extension)
}

/// New name as shown in the list, with folders if the format has some.
pub fn new_name(row: &Row, s: &Settings) -> String {
    let Some(new) = new_path(row, s) else { return String::new() };
    let base = row.data.path.parent().unwrap_or(Path::new(""));
    new.strip_prefix(base).unwrap_or(&new).to_string_lossy().into_owned()
}

// ------------------------------------------------------------ jobs

pub enum Msg {
    Progress(usize, usize),
    Note(String),
    Status(String),
    /// What is being done right now; `true` if it takes the place of the line before.
    Doing(String, bool),
    Scanned(Vec<FileData>),
    Updated(usize, Result<Box<FileData>, String>, Option<(PathBuf, PathBuf)>),
    /// A file that is not in the list looks as before.
    Restored(Box<FileData>),
    Duplicates(Vec<FileData>, Vec<Vec<usize>>),
    Plans(Vec<Plan>),
    Restructured(Vec<(PathBuf, PathBuf, Result<(), String>)>),
    Converted(PathBuf, Result<PathBuf, String>),
    Clipped(PathBuf, Result<PathBuf, String>),
    /// A song got its mark for the online quiz; other changes on screen stay.
    Marked(Box<FileData>),
    Imported(Vec<FileData>),
    Missing(HashSet<PathBuf>),
    Releases(Result<Vec<Release>, String>),
    AlbumLoaded(Box<Result<Album, String>>),
    Cover(String, Result<Option<Vec<u8>>, String>),
    /// What a song was released on.
    Records(PathBuf, Result<online::Records, String>),
    Article(PathBuf, Result<Option<online::Article>, String>),
    /// The verdict, if it was asked for, and proposals for further fields.
    Checked(PathBuf, Option<Box<Check>>, Vec<(usize, Extra)>),
    /// A cover somebody proposed, with its link.
    Picture(PathBuf, String, Result<Pic, String>),
}

/// The window with the verdicts on some songs.
#[derive(Default)]
pub struct CheckView {
    pub paths: Vec<PathBuf>,
    /// Hides the songs that are fine.
    pub only_open: bool,
    /// Song, value (artist, title, year, genre, film) and text while it is typed.
    pub editing: Option<(PathBuf, usize, String)>,
}

/// The window that shows what is known about one song.
#[derive(Default)]
pub struct Lookup {
    pub path: PathBuf,
    /// Words for the search on the web.
    pub words: String,
    /// `None` while the answer is on its way.
    pub records: Option<Result<online::Records, String>>,
    pub article: Option<Result<Option<online::Article>, String>>,
    /// Own facts for the quiz while they are typed; an empty one is not in the row yet.
    pub facts: Vec<quiz::Fact>,
    /// The window to return to.
    pub back: Option<CheckView>,
}

#[derive(Clone)]
pub struct Worker {
    tx: Sender<Msg>,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
}

impl Worker {
    pub fn send(&self, m: Msg) {
        // Fails only while the program is closing.
        let _ = self.tx.send(m);
        self.ctx.request_repaint();
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Reports progress; `false` means the person pressed cancel.
    pub fn step(&self, done: usize, total: usize) -> bool {
        if done % 16 == 0 || total < 200 {
            self.send(Msg::Progress(done, total));
        }
        !self.cancelled()
    }
}

pub struct Job {
    pub title: &'static str,
    rx: Receiver<Msg>,
    pub cancel: Arc<AtomicBool>,
    pub done: usize,
    pub total: usize,
    /// What it is doing, and since when.
    pub doing: Option<(String, Instant)>,
}

pub fn start(ctx: &egui::Context, title: &'static str, work: impl FnOnce(Worker) + Send + 'static) -> Job {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let w = Worker { tx, cancel: cancel.clone(), ctx: ctx.clone() };
    std::thread::spawn(move || {
        let ctx = w.ctx.clone();
        online::stop_with(w.cancel.clone());
        let teller = w.clone();
        online::tell_with(Some(Box::new(move |line, instead| teller.send(Msg::Doing(format!("    {line}"), instead)))));
        work(w);
        // Or the window would wait for more.
        online::tell_with(None);
        ctx.request_repaint();
    });
    Job { title, rx, cancel, done: 0, total: 0, doing: None }
}

/// Reads many files with a few threads and hands them over in the original order.
fn read_all(w: &Worker, paths: &[PathBuf], mut take: impl FnMut(Vec<FileData>)) -> Vec<String> {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 6);
    let mut errors = Vec::new();
    let mut done = 0;
    for block in paths.chunks(threads * 12) {
        if w.cancelled() {
            break;
        }
        let part = block.len().div_ceil(threads);
        let read: Vec<Result<FileData, String>> = std::thread::scope(|s| {
            let handles: Vec<_> = block
                .chunks(part)
                .map(|c| s.spawn(move || c.iter().map(|p| tags::read(p).map_err(|e| format!("{}: {e}", p.display()))).collect::<Vec<_>>()))
                .collect();
            handles.into_iter().flat_map(|h| h.join().unwrap_or_else(|_| vec![Err(tr("Lesefehler", "Read error").to_string())])).collect()
        });
        let mut good = Vec::new();
        for r in read {
            match r {
                Ok(f) => good.push(f),
                Err(e) => errors.push(e),
            }
        }
        take(good);
        done += block.len();
        w.send(Msg::Progress(done, paths.len()));
    }
    errors
}

/// Compares names so that "2" comes before "10".
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.as_str(), b.as_str());
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    loop {
        let (n, m) = (digits(x), digits(y));
        if n > 0 && m > 0 {
            let (p, q) = (x[..n].trim_start_matches('0'), y[..m].trim_start_matches('0'));
            let o = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
            if o.is_ne() {
                return o;
            }
            (x, y) = (&x[n..], &y[m..]);
            continue;
        }
        match (x.chars().next(), y.chars().next()) {
            (Some(c), Some(d)) if c == d => (x, y) = (&x[c.len_utf8()..], &y[d.len_utf8()..]),
            (c, d) => return c.cmp(&d),
        }
    }
}

fn collect(folder: &Path, deep: bool, file_type: usize, wanted: &str) -> Vec<PathBuf> {
    let types = file_type.checked_sub(1).map(|n| tags::TYPES[n].1);
    let mut v: Vec<PathBuf> = walkdir::WalkDir::new(folder)
        .follow_links(true)
        .max_depth(if deep { usize::MAX } else { 1 })
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| tags::is_audio(p) && types.is_none_or(|t| t.contains(&tags::extension(p).as_str())))
        .filter(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            !name.starts_with(".consigliere-") && mask::matches(wanted, &name)
        })
        .collect();
    v.sort_by_cached_key(|p| p.clone());
    v.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
    v
}

/// How many albums the songs in a folder belong to.
fn albums_in(folder: &Path) -> usize {
    let songs = collect(folder, false, 0, "");
    songs.iter().filter_map(|p| tags::read(p).ok()).map(|f| f.values[fields::ALBUM].trim().to_lowercase()).collect::<HashSet<_>>().len()
}

// ------------------------------------------------------------ state

/// The steps under "Texte aufräumen", from top to bottom.
fn tidy(values: &mut [String], s: &Settings) {
    for task in s.workflow.iter().filter(|t| t.active) {
        let text_fields = [fields::ARTIST, fields::ALBUM, fields::TITLE, fields::ALBUM_ARTIST, fields::COMPOSER];
        for &f in if task.fields.is_empty() { &text_fields[..] } else { &task.fields } {
            let v = task.step.run(&values[f], &s.case).trim().to_string();
            if !v.is_empty() || !s.keep_if_empty {
                values[f] = v;
            }
        }
    }
}

/// Columns of the list of excerpts that can be sorted.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ClipColumn {
    On,
    Start,
    Length,
    Total,
    Year,
    Field(usize),
    Picture,
    Facts,
    Source,
    Target,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Edit,
    Restructure,
    Duplicates,
    Library,
    Clips,
}

#[derive(Clone, Copy, PartialEq)]
pub enum RightTab {
    Template,
    Quick,
    Online,
}

#[derive(Clone, Copy, PartialEq)]
pub enum What {
    Both,
    Tags,
    Names,
}

pub struct TagEditor {
    pub row: usize,
    pub tab: usize,
    pub values: Vec<String>,
    pub user: Vec<(String, String)>,
    pub pics: Vec<Pic>,
    pub pics_changed: bool,
    pub people: Vec<(String, String)>,
    /// All tags of the file, for the comparison.
    pub sides: Vec<tags::Side>,
    pub picked: Vec<Pick>,
    pub only_different: bool,
    pub error: Option<String>,
}

impl TagEditor {
    /// The value that will be saved.
    pub fn current(&self, key: &Pick) -> &str {
        match key {
            Pick::Field(i) => &self.values[*i],
            Pick::User(k) => self.user.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map_or("", |(_, v)| v),
        }
    }

    pub fn agrees(&self, side: &tags::Side, key: &Pick) -> bool {
        match key {
            Pick::Field(i) => side.agrees(*i, self.current(key)),
            Pick::User(k) => ["", self.current(key)].contains(&side.user_value(k)),
        }
    }

    /// Everything at least one tag has a value for.
    pub fn compared(&self) -> Vec<Pick> {
        let mut list: Vec<Pick> = (0..fields::count()).filter(|&i| self.sides.iter().any(|s| !s.values[i].is_empty())).map(Pick::Field).collect();
        let mut names: Vec<&String> = Vec::new();
        for (k, _) in self.sides.iter().flat_map(|s| &s.user) {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(k)) {
                names.push(k);
            }
        }
        list.extend(names.into_iter().cloned().map(Pick::User));
        list
    }

    pub fn differs(&self, key: &Pick) -> bool {
        self.sides.iter().any(|s| !self.agrees(s, key))
    }

    /// Takes the value of one tag for all of them.
    pub fn pick(&mut self, side: usize, key: Pick) {
        // A shortened copy of the current value does not replace it.
        if !self.agrees(&self.sides[side], &key) {
            match &key {
                Pick::Field(i) => {
                    self.values[*i] = self.sides[side].values[*i].clone();
                    if fields::FIELDS[*i].code == "IP" {
                        self.people = tags::text_to_people(&self.values[*i]);
                    }
                }
                Pick::User(k) => {
                    let v = self.sides[side].user_value(k).to_string();
                    match self.user.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(k)) {
                        Some(u) => u.1 = v,
                        None => self.user.push((k.clone(), v)),
                    }
                }
            }
        }
        if !self.picked.contains(&key) {
            self.picked.push(key);
        }
    }
}

#[derive(Default)]
pub struct OnlineState {
    pub artist: String,
    pub album: String,
    pub releases: Vec<Release>,
    pub chosen: Option<usize>,
    pub loaded: Option<Album>,
    pub cover: Option<Vec<u8>>,
    pub message: String,
    /// Artist, album, year, genre is not offered by the server; see `OnlineUse`.
    pub using: OnlineUse,
}

pub struct OnlineUse {
    pub artist: bool,
    pub album: bool,
    pub year: bool,
    pub track: bool,
    pub title: bool,
    pub composer: bool,
    pub publisher: bool,
    pub credits: bool,
    pub cover: bool,
}

impl Default for OnlineUse {
    fn default() -> Self {
        OnlineUse { artist: true, album: true, year: true, track: true, title: true, composer: true, publisher: true, credits: false, cover: true }
    }
}

#[derive(Default)]
pub struct DupState {
    pub files: Vec<FileData>,
    pub groups: Vec<Vec<usize>>,
    pub marked: Vec<bool>,
    pub gone: HashSet<usize>,
    pub target: PathBuf,
}

#[derive(Default)]
pub struct LibState {
    pub view: usize,
    /// Chosen branch in the tree.
    pub branch: Vec<String>,
    pub playlist: Option<usize>,
    pub search: String,
    pub rules: Vec<Rule>,
    pub use_rules: bool,
    pub shown: Vec<usize>,
    pub shown_for: Option<(u64, String)>,
    pub tree: Vec<(String, Vec<String>)>,
    pub tree_for: Option<(u64, usize, bool)>,
    pub selected: BTreeSet<usize>,
    pub anchor: usize,
    pub sort: (usize, bool),
    pub new_name: String,
    pub import_folder: PathBuf,
}

pub struct ConvertState {
    pub preset: usize,
    pub folder: Option<PathBuf>,
    pub queue: Vec<PathBuf>,
    pub log: Vec<(PathBuf, Result<PathBuf, String>)>,
    pub edit: bool,
}

/// One line of the preview.
#[derive(Clone, PartialEq, Debug)]
pub struct PreviewLine {
    pub path: PathBuf,
    pub field: String,
    pub old: String,
    pub new: String,
}

/// One action that can be taken back.
pub struct UndoStep {
    pub title: &'static str,
    /// Old and new path.
    moves: Vec<(PathBuf, PathBuf)>,
    files: Option<Arc<Undo>>,
}

/// Limits for what is kept to take actions back; the latest one always stays.
const UNDO_STEPS: usize = 20;
const UNDO_BYTES: u64 = 2_000_000_000;

pub enum Dialog {
    Options(usize),
    Workflow,
    Variables,
    Columns,
    Log,
    About,
    Convert(ConvertState),
    RemoveTags([bool; 6]),
    Preview { lines: Vec<PreviewLine>, what: What },
    Import { head: Vec<String>, rows: Vec<Vec<String>>, map: Vec<Option<usize>> },
    Confirm { text: String, yes: Confirmed },
    Properties(usize),
    Lookup(Box<Lookup>),
    Check(CheckView),
    /// How to connect Claude, and the window to return to.
    Claude(Option<CheckView>),
}

#[derive(Clone, PartialEq)]
pub enum Confirmed {
    Scan,
    OpenFolder(PathBuf),
    TrashRows,
    TrashDuplicates,
    TrashLibrary,
    Restructure,
    Quit,
}

pub struct App {
    pub s: Settings,
    pub page: Page,
    pub right: RightTab,
    pub rows: Vec<Row>,
    pub selected: BTreeSet<usize>,
    pub cursor: (usize, usize),
    pub anchor: usize,
    /// Row, column and text of the cell being edited.
    pub editing: Option<(usize, usize, String)>,
    pub focus_edit: bool,
    pub scroll_to: Option<usize>,
    pub row_mode: bool,
    pub sort: Option<(usize, bool)>,
    /// The same for the list of excerpts, which has columns of its own.
    pub clip_sort: Option<(ClipColumn, bool)>,
    /// The song that was checked or unchecked last; a range begins there.
    clip_anchor: Option<PathBuf>,
    /// Cover of the song the pointer rests on in that list, `None` if it cannot be read.
    pub clip_cover: Option<(PathBuf, Option<egui::TextureHandle>)>,
    /// The file mask the list was read with.
    pub mask_used: String,
    /// File type and filter rows the list was read with.
    pub type_used: usize,
    pub filter_used: Vec<Rule>,
    pub job: Option<Job>,
    pub net: Option<Job>,
    /// What the check of the songs has done so far, line by line.
    pub trail: Vec<String>,
    pub status: String,
    pub log: Vec<String>,
    pub log_unread: bool,
    pub dialog: Option<Dialog>,
    pub editor: Option<TagEditor>,
    pub template_pic: Option<Pic>,
    pub template_pic_on: bool,
    pub template_pic_append: bool,
    pub undo: Vec<UndoStep>,
    pub renamed_now: Vec<(PathBuf, PathBuf)>,
    /// What the running job keeps of changed files.
    undo_now: Option<Arc<Undo>>,
    pub folders: HashMap<PathBuf, Vec<PathBuf>>,
    pub goto: String,
    pub reveal: bool,
    pub online: OnlineState,
    pub plans: Vec<Plan>,
    pub plan_name: Option<(Vec<String>, String)>,
    pub dup: DupState,
    pub lib: Library,
    pub lib_error: Option<String>,
    pub libs: LibState,
    pub show_tree: bool,
    pub show_right: bool,
    pub show_filter: bool,
    pub textures: HashMap<String, egui::TextureHandle>,
    /// Pictures of the file in the quick view.
    pub quick: Option<(PathBuf, Vec<Pic>)>,
    /// Choices for excerpts by song; they outlast a change of folder.
    pub clips: HashMap<PathBuf, clip::Mark>,
    /// Start or length of an excerpt has changed since they were saved.
    pub clips_changed: bool,
    /// Why the saved ones could not be read; then they are not replaced either.
    clips_error: Option<String>,
    /// Songs handed to Claude and its proposals.
    pub share: Share,
    pub player: Option<clip::Player>,
    pub quitting: bool,
    pub remember: bool,
}

impl App {
    /// `folder` is opened instead of the last one.
    pub fn new(ctx: &egui::Context, remember: bool, folder: Option<PathBuf>) -> Self {
        let mut s = Settings::load();
        let given = folder.is_some();
        if let Some(f) = folder {
            s.folder = f;
            // The picture of the window should show the whole folder.
            s.sub_folders |= !remember;
        }
        crate::i18n::set_english(s.english);
        let (lib, lib_error) = match Library::load(&library_file()) {
            Ok(l) => (l, None),
            Err(e) => (Library::default(), Some(e)),
        };
        let (clips, clips_error) = match clip::load_times(&times_file()) {
            Ok(l) => (l.into_iter().map(|t| (t.path, clip::Mark { start: t.start, seconds: t.seconds, id: t.id, ..Default::default() })).collect(), None),
            Err(e) => (HashMap::new(), Some(e)),
        };
        let mut app = App {
            goto: s.folder.to_string_lossy().into_owned(),
            page: Page::Edit,
            right: RightTab::Template,
            rows: Vec::new(),
            selected: BTreeSet::new(),
            cursor: (0, 0),
            anchor: 0,
            editing: None,
            focus_edit: false,
            scroll_to: None,
            row_mode: true,
            sort: None,
            clip_sort: None,
            clip_anchor: None,
            clip_cover: None,
            mask_used: String::new(),
            type_used: 0,
            filter_used: Vec::new(),
            job: None,
            net: None,
            trail: Vec::new(),
            status: tr("Bereit", "Ready").into(),
            log: Vec::new(),
            log_unread: false,
            dialog: None,
            editor: None,
            template_pic: None,
            template_pic_on: false,
            template_pic_append: false,
            undo: Vec::new(),
            renamed_now: Vec::new(),
            undo_now: None,
            folders: HashMap::new(),
            reveal: true,
            online: OnlineState::default(),
            plans: Vec::new(),
            plan_name: None,
            dup: DupState::default(),
            lib,
            lib_error,
            libs: LibState { sort: (1, true), rules: vec![Rule::default()], ..Default::default() },
            show_tree: true,
            show_right: true,
            show_filter: true,
            textures: HashMap::new(),
            quick: None,
            clips,
            clips_changed: false,
            clips_error,
            share: Share::default(),
            player: None,
            quitting: false,
            remember,
            s,
        };
        if let Some(e) = app.clips_error.clone() {
            app.note(format!("{}: {e}", tr("Gemerkte Zeiten der Ausschnitte nicht lesbar", "Saved times of the excerpts cannot be read")));
        }
        if remember {
            match Share::load(Some(crate::share::folder())) {
                Ok(s) => app.share = s,
                Err(e) => app.note(format!("{}: {e}", tr("Austausch mit Claude nicht möglich", "Exchange with Claude is not possible"))),
            }
        }
        if (given || app.s.auto_scan) && app.s.folder.is_dir() {
            app.scan(ctx);
        }
        app
    }

    /// Keeps start and length of the excerpts, in the settings of the program and not in the songs.
    pub fn save_times(&mut self) {
        if !std::mem::take(&mut self.clips_changed) || !self.remember || self.clips_error.is_some() {
            return;
        }
        if let Err(e) = clip::save_times(&times_file(), &self.clips) {
            self.note(format!("{}: {e}", tr("Zeiten der Ausschnitte nicht gespeichert", "Times of the excerpts not saved")));
        }
    }

    /// A song has moved; what was chosen for its excerpt goes along.
    fn clip_moved(&mut self, from: &Path, to: &Path) {
        if let Some(m) = self.clips.remove(from) {
            self.clips_changed |= m.has_times();
            self.clips.insert(to.to_path_buf(), m);
        }
    }

    /// New rows: times are found again by the mark, if the file has another name now.
    fn know_clips(&mut self, from: usize) {
        for r in &self.rows[from..] {
            let Ok(Some(id)) = quiz::id_of(&r.data.user) else { continue };
            let known = self.clips.get(&r.data.path).is_some_and(|m| m.id.as_ref() == Some(&id));
            let other = if known { None } else { self.clips.values().find(|m| m.has_times() && m.id.as_ref() == Some(&id)).map(|m| (m.start, m.seconds)) };
            let m = self.clips.entry(r.data.path.clone()).or_default();
            m.is_song(Some(id));
            if let (Some((start, seconds)), false) = (other, m.has_times()) {
                (m.start, m.seconds) = (start, seconds);
                self.clips_changed = true;
            }
        }
    }

    pub fn save_all(&mut self) {
        self.save_times();
        if !self.remember {
            return;
        }
        if let Err(e) = self.s.save() {
            self.note(format!("{}: {e}", tr("Einstellungen nicht gespeichert", "Settings not saved")));
        }
        // A library that could not be read must not be overwritten.
        if self.lib.changed && self.lib_error.is_none() {
            if let Err(e) = self.lib.save(&library_file()) {
                self.note(format!("{}: {e}", tr("Bibliothek nicht gespeichert", "Library not saved")));
            }
        }
    }

    pub fn note(&mut self, line: String) {
        self.log.push(line);
        self.log_unread = true;
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn unsaved(&self) -> usize {
        self.rows.iter().filter(|r| r.tags_changed() || r.name.is_some()).count()
    }

    /// Runs the action, or asks first if edits would be lost.
    pub fn guarded(&mut self, ctx: &egui::Context, action: Confirmed) {
        let n = self.unsaved();
        if n == 0 {
            self.confirmed(ctx, action);
        } else {
            let text = format!(
                "{n} {}",
                tr("Zeilen haben Änderungen, die noch nicht in den Dateien stehen. Trotzdem fortfahren?", "rows have changes that are not in the files yet. Continue anyway?")
            );
            self.dialog = Some(Dialog::Confirm { text, yes: action });
        }
    }

    pub fn confirmed(&mut self, ctx: &egui::Context, action: Confirmed) {
        // A running job refers to rows by their position.
        if self.busy() && !matches!(action, Confirmed::Quit) {
            self.status = tr("Bitte warten, bis die laufende Arbeit fertig ist.", "Please wait until the current work is finished.").into();
            return;
        }
        match action {
            Confirmed::Scan => self.scan(ctx),
            Confirmed::OpenFolder(p) => {
                self.set_folder(p);
                self.scan(ctx);
            }
            Confirmed::TrashRows => self.trash_rows(),
            Confirmed::TrashDuplicates => self.duplicates_away(None),
            Confirmed::TrashLibrary => self.library_trash(),
            Confirmed::Restructure => self.restructure(ctx),
            Confirmed::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    pub fn set_folder(&mut self, p: PathBuf) {
        self.goto = p.to_string_lossy().into_owned();
        self.s.folder = p;
        self.reveal = true;
    }

    fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
        self.selected.clear();
        self.cursor = (0, self.cursor.1);
        self.anchor = 0;
        self.editing = None;
        self.editor = None;
        self.sort = None;
        self.clip_sort = None;
        self.quick = None;
        self.number_rows();
    }

    /// Gives every row its counter value.
    pub fn number_rows(&mut self) {
        let mut n = self.s.counter_start;
        let mut folder: Option<PathBuf> = None;
        for r in &mut self.rows {
            let f = r.data.path.parent().map(Path::to_path_buf);
            if self.s.counter_per_folder && f != folder {
                n = self.s.counter_start;
                folder = f;
            }
            if r.skip {
                r.counter.clear();
            } else {
                r.counter = format!("{n:0w$}", w = self.s.counter_width as usize + 1);
                n += 1;
            }
        }
    }

    /// Rows an action applies to: everything that is not skipped.
    pub fn active(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| !self.rows[i].skip).collect()
    }

    pub fn chosen(&self) -> Vec<usize> {
        if self.selected.is_empty() {
            Some(self.cursor.0).filter(|&r| r < self.rows.len()).into_iter().collect()
        } else {
            self.selected.iter().copied().filter(|&r| r < self.rows.len()).collect()
        }
    }

    // ---------------------------------------------------- scanning

    pub fn scan(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let folder = self.s.folder.clone();
        let (deep, kind, mask) = (self.s.sub_folders, self.s.file_type, self.s.mask.clone());
        self.set_rows(Vec::new());
        self.mask_used.clone_from(&mask);
        self.type_used = kind;
        self.filter_used = self.filter_now();
        self.scan_paths(ctx, move || collect(&folder, deep, kind, &mask), true);
    }

    /// The filter rows that count at the moment.
    pub fn filter_now(&self) -> Vec<Rule> {
        if self.s.filter_on { crate::filter::in_use(&self.s.filters) } else { Vec::new() }
    }

    pub fn scan_list(&mut self, ctx: &egui::Context, list: Vec<PathBuf>) {
        if self.busy() {
            return;
        }
        self.set_rows(Vec::new());
        self.page = Page::Edit;
        self.scan_paths(ctx, move || list, false);
    }

    fn scan_paths(&mut self, ctx: &egui::Context, list: impl FnOnce() -> Vec<PathBuf> + Send + 'static, use_filter: bool) {
        let s = self.s.clone();
        let rules = if use_filter && s.filter_on { s.filters.clone() } else { Vec::new() };
        let filter = match Filter::new(&rules) {
            Ok(f) => f,
            Err(e) => {
                self.status = format!("{}: {e}", tr("Filter fehlerhaft", "Filter is not valid"));
                return;
            }
        };
        self.status.clear();
        self.job = Some(start(ctx, tr("Dateien lesen", "Reading files"), move |w| {
            let errors = read_all(&w, &list(), |mut files| {
                files.retain(|f| filter.matches(&plain_source(f, &s)));
                w.send(Msg::Scanned(files));
            });
            errors.into_iter().for_each(|e| w.send(Msg::Note(e)));
        }));
    }

    pub fn open_playlist(&mut self, ctx: &egui::Context, path: &Path) {
        match crate::lists::read_playlist(path) {
            Ok(list) => {
                let (there, gone): (Vec<PathBuf>, Vec<PathBuf>) = list.into_iter().partition(|p| p.is_file());
                for g in gone {
                    self.note(format!("{}: {}", tr("Nicht gefunden", "Not found"), g.display()));
                }
                self.scan_list(ctx, there.into_iter().filter(|p| tags::is_audio(p)).collect());
            }
            Err(e) => self.status = e,
        }
    }

    // ---------------------------------------------------- template and update

    /// Runs only the steps for tidying texts, over these rows.
    pub fn tidy_rows(&mut self, rows: &[usize]) {
        let s = self.s.clone();
        self.change_rows(rows, |_, values| tidy(values, &s));
    }

    pub fn case_rows(&mut self, rows: &[usize], field: usize, case: text::Case) {
        let rules = self.s.case.clone();
        self.change_rows(rows, |_, values| values[field] = text::change_case(&values[field], case, &rules));
    }

    /// Copies a value of the list of excerpts to all checked songs, or only to those where it is missing.
    pub fn fill_clips(&mut self, from: usize, column: ClipColumn, only_empty: bool) {
        let field = |r: &Row| match column {
            ClipColumn::Year => Some(r.year_field()),
            ClipColumn::Field(f) => Some(f),
            _ => None,
        };
        let Some(value) = field(&self.rows[from]).map(|f| self.rows[from].values[f].clone()) else { return };
        let there = |r: &Row| if column == ClipColumn::Year { !r.year().is_empty() } else { field(r).is_some_and(|f| !r.values[f].trim().is_empty()) };
        let rows: Vec<usize> = self.checked().into_iter().filter(|&i| !(only_empty && there(&self.rows[i]))).collect();
        self.change_rows(&rows, |r, values| {
            if let Some(f) = field(r) {
                values[f].clone_from(&value);
            }
        });
    }

    /// Changes values on the screen only and says how many songs that concerns.
    fn change_rows(&mut self, rows: &[usize], change: impl Fn(&Row, &mut Vec<String>)) {
        self.finish_edit();
        let mut n = 0;
        for &i in rows {
            let mut values = self.rows[i].values.clone();
            change(&self.rows[i], &mut values);
            n += usize::from(self.rows[i].set_values(values));
        }
        self.status = format!("{n} {}", tr("Lieder geändert, noch nicht gespeichert", "songs changed, not saved yet"));
    }

    /// Takes the values from the file again. What was found out about the song stays.
    pub fn revert_rows(&mut self, rows: &[usize]) {
        for &i in rows {
            let (skip, check, extras) = (self.rows[i].skip, self.rows[i].check.take(), std::mem::take(&mut self.rows[i].extras));
            self.rows[i] = Row::new(self.rows[i].data.clone());
            (self.rows[i].skip, self.rows[i].check, self.rows[i].extras) = (skip, check, extras);
        }
        self.number_rows();
    }

    pub fn apply_template(&mut self) {
        self.editing = None;
        self.number_rows();
        let s = self.s.clone();
        let mut changed = 0;
        for i in self.active() {
            let row = &self.rows[i];
            let mut values = row.values.clone();
            for (f, line) in s.template.iter().enumerate().filter(|(_, l)| l.on) {
                let mut v = vars::expand(&line.value, &source(row, &s), None).trim().to_string();
                if f == fields::TRACK || f == fields::DISC {
                    v = text::pad_number(&v, &s.pad_tags);
                }
                if !v.is_empty() || !s.keep_if_empty {
                    values[f] = v;
                }
            }
            tidy(&mut values, &s);
            let row = &mut self.rows[i];
            changed += usize::from(row.set_values(values));
            if let (true, Some(p)) = (self.template_pic_on, &self.template_pic) {
                row.pics = Some(if self.template_pic_append { PicChange::Append(p.clone()) } else { PicChange::Swap(p.clone()) });
                row.result = None;
            }
        }
        self.status = format!("{changed} {}", tr("Zeilen geändert, noch nicht gespeichert", "rows changed, not saved yet"));
    }

    /// Rows "Update" has something to do for: whether tags are written, and the new path.
    fn affected(&self, what: What) -> Vec<(usize, bool, Option<PathBuf>)> {
        let mut list = Vec::new();
        for i in self.active() {
            let row = &self.rows[i];
            let rename = what == What::Names || (what == What::Both && (self.s.rename_on || row.name.is_some()));
            let target = if rename { new_path(row, &self.s).filter(|p| *p != row.data.path) } else { None };
            let write = what != What::Names && row.tags_changed();
            if write || target.is_some() {
                list.push((i, write, target));
            }
        }
        list
    }

    pub fn preview_lines(&self, what: What) -> Vec<PreviewLine> {
        let mut lines = Vec::new();
        for (i, write, target) in self.affected(what) {
            let row = &self.rows[i];
            let mut own = row.preview(target.as_deref(), self.s.remove_old_tags);
            if !write {
                // Only the new name.
                own.drain(..own.len().saturating_sub(1));
            }
            lines.extend(own);
        }
        lines
    }

    /// Saves, or first shows what would change if there are several files.
    pub fn update(&mut self, ctx: &egui::Context, what: What) {
        if self.busy() {
            return;
        }
        self.finish_edit();
        self.number_rows();
        if self.s.preview && self.affected(what).len() > 1 {
            self.dialog = Some(Dialog::Preview { lines: self.preview_lines(what), what });
        } else {
            self.save(ctx, what);
        }
    }

    /// Settings for a job whose changes can be taken back.
    fn undoable(&mut self) -> WriteSettings {
        self.renamed_now.clear();
        let undo = Arc::new(Undo::new());
        self.undo_now = Some(undo.clone());
        WriteSettings { undo: Some(undo), ..self.s.write_settings() }
    }

    pub fn save(&mut self, ctx: &egui::Context, what: What) {
        if self.busy() {
            return;
        }
        let work: Vec<_> = self
            .affected(what)
            .into_iter()
            .map(|(i, write, target)| (i, self.rows[i].data.path.clone(), write.then(|| self.rows[i].changes()), target))
            .collect();
        if work.is_empty() {
            self.status = tr("Nichts zu tun: Es gibt keine Änderungen.", "Nothing to do: there are no changes.").into();
            return;
        }
        let ws = self.undoable();
        let (cover_file, cover_max) = (self.s.cover_file, self.s.cover_max);
        self.job = Some(start(ctx, tr("Dateien aktualisieren", "Updating files"), move |w| {
            let total = work.len();
            let mut covers = cover::Folders::default();
            for (n, (i, path, changes, target)) in work.into_iter().enumerate() {
                if !w.step(n, total) {
                    break;
                }
                let mut now = path.clone();
                let mut moved = None;
                let result = (|| {
                    let written = changes.is_some();
                    let mut pictures = None;
                    if let Some(c) = changes {
                        let c = c?;
                        tags::write(&path, &c, &ws)?;
                        pictures = c.pictures;
                    }
                    if let Some(t) = target {
                        files::rename(&path, &t)?;
                        now = t.clone();
                        moved = Some((path.clone(), t));
                    }
                    let data = tags::read(&now)?;
                    if cover_file && written {
                        match pictures {
                            Some(p) => covers.add(&now, &p),
                            None if data.pictures > 0 && !now.with_file_name(cover::FILE).exists() => covers.add(&now, &tags::read_pictures(&now)?),
                            None => {}
                        }
                    }
                    Ok(Box::new(data))
                })();
                w.send(Msg::Updated(i, result, moved));
            }
            if let Some(undo) = &ws.undo {
                covers.write(albums_in, cover_max, undo).into_iter().for_each(|n| w.send(Msg::Note(n)));
            }
        }));
    }

    /// Runs one step on every chosen file and reads it again.
    pub fn each_file(&mut self, ctx: &egui::Context, title: &'static str, step: impl Fn(&Path, &WriteSettings) -> Result<(), String> + Send + 'static) {
        if self.busy() {
            return;
        }
        let work: Vec<(usize, PathBuf)> = self.active().into_iter().map(|i| (i, self.rows[i].data.path.clone())).collect();
        let ws = self.undoable();
        self.job = Some(start(ctx, title, move |w| {
            let total = work.len();
            for (n, (i, p)) in work.into_iter().enumerate() {
                if !w.step(n, total) {
                    break;
                }
                w.send(Msg::Updated(i, step(&p, &ws).and_then(|_| tags::read(&p)).map(Box::new), None));
            }
        }));
    }

    pub fn sync(&mut self, ctx: &egui::Context, direction: Sync, only_empty: bool, remove: bool) {
        self.each_file(ctx, tr("ID3 abgleichen", "Synchronising ID3"), move |p, ws| tags::sync_id3(p, direction, only_empty, remove, ws));
    }

    fn keep_step(&mut self, step: UndoStep) {
        self.undo.push(step);
        let size = |s: &UndoStep| s.files.as_ref().map_or(0, |f| f.bytes());
        while self.undo.len() > 1 && (self.undo.len() > UNDO_STEPS || self.undo.iter().map(size).sum::<u64>() > UNDO_BYTES) {
            self.undo.remove(0);
        }
    }

    /// Takes the latest action back: first the names, then the content of the files.
    pub fn undo_last(&mut self, ctx: &egui::Context) {
        if self.busy() || self.undo.is_empty() {
            return;
        }
        self.finish_edit();
        if self.unsaved() > 0 {
            self.status = tr("Bitte zuerst die Änderungen speichern oder verwerfen.", "Please save or discard the changes first.").into();
            return;
        }
        let Some(step) = self.undo.pop() else { return };
        self.editor = None;
        self.quick = None;
        self.move_back(step.moves);
        let Some(undo) = step.files else { return };
        let rows: HashMap<PathBuf, (usize, PathBuf)> =
            self.rows.iter().enumerate().filter_map(|(i, r)| Some((r.data.path.canonicalize().ok()?, (i, r.data.path.clone())))).collect();
        self.job = Some(start(ctx, tr("Rückgängig machen", "Undoing"), move |w| {
            let list = undo.entries();
            let (total, mut bad) = (list.len(), 0);
            for (n, e) in list.iter().rev().enumerate() {
                // Not stopped halfway: what is kept of the old files is gone afterwards.
                w.step(n, total);
                let done = e.restore();
                if done.is_err() {
                    bad += 1;
                }
                match (rows.get(&e.path), done) {
                    (Some((i, path)), done) => w.send(Msg::Updated(*i, done.and_then(|_| tags::read(path)).map(Box::new), None)),
                    (None, Err(x)) => w.send(Msg::Note(format!("{}: {x}", e.path.display()))),
                    (None, Ok(())) => {
                        if let (false, Ok(data)) = (e.is_new(), tags::read(&e.path)) {
                            w.send(Msg::Restored(Box::new(data)));
                        }
                    }
                }
            }
            let mut text = format!("{} {}", total - bad, tr("Dateien sind wieder wie vorher", "files are as before"));
            if bad > 0 {
                text += &format!(", {bad} {}", tr("nicht (siehe Meldungen)", "are not (see messages)"));
            }
            w.send(Msg::Status(text));
        }));
    }

    fn move_back(&mut self, list: Vec<(PathBuf, PathBuf)>) {
        if list.is_empty() {
            return;
        }
        let mut n = 0;
        for (old, new) in list.into_iter().rev() {
            match files::rename(&new, &old) {
                Ok(()) => {
                    n += 1;
                    self.clip_moved(&new, &old);
                    for r in self.rows.iter_mut().filter(|r| r.data.path == new) {
                        r.data.path = old.clone();
                        r.result = None;
                    }
                    if let Some(f) = self.lib.files.iter().find(|f| f.path == new) {
                        let mut f = f.clone();
                        f.path = old.clone();
                        self.lib.follow(&new, &f);
                    }
                }
                Err(e) => self.note(format!("{}: {e}", new.display())),
            }
        }
        self.status = format!("{n} {}", tr("Dateien heißen wieder wie vorher", "files have their old names again"));
    }

    // ---------------------------------------------------- list handling

    pub fn finish_edit(&mut self) {
        let Some((row, col, text)) = self.editing.take() else { return };
        let Some(r) = self.rows.get_mut(row) else { return };
        match self.s.columns.get(col) {
            Some(Column::Field(f)) if r.values[*f] != text => r.values[*f] = text,
            Some(Column::Name | Column::NewName) => {
                let current = vars::stem(&r.data.path);
                r.name = Some(text.trim().to_string()).filter(|t| !t.is_empty() && *t != current);
            }
            _ => return,
        }
        r.result = None;
    }

    pub fn begin_edit(&mut self, row: usize, col: usize) {
        self.finish_edit();
        let Some(r) = self.rows.get(row) else { return };
        let text = match self.s.columns.get(col) {
            Some(Column::Field(f)) => r.values[*f].clone(),
            Some(Column::Name | Column::NewName) => r.name.clone().unwrap_or_else(|| vars::stem(&r.data.path)),
            _ => return,
        };
        self.cursor = (row, col);
        self.editing = Some((row, col, text));
        self.focus_edit = true;
    }

    pub fn cell_text(&self, row: &Row, c: &Column) -> String {
        let d = &row.data;
        match c {
            Column::Skip | Column::Vbr => String::new(),
            Column::Check => row.verdict().map_or("", |s| s.name()).into(),
            Column::Name => d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            Column::NewName => new_name(row, &self.s),
            Column::Result => match &row.result {
                Some(Ok(t)) => t.clone(),
                Some(Err(e)) => e.clone(),
                None if row.tags_changed() || row.name.is_some() => tr("geändert", "changed").into(),
                None => String::new(),
            },
            Column::Field(i) => row.values[*i].clone(),
            Column::Pictures => match (&row.pics, row.picture_count()) {
                (Some(_), n) => format!("{n}*"),
                (None, 0) => String::new(),
                (None, n) => n.to_string(),
            },
            Column::Bitrate => d.audio.bitrate.to_string(),
            Column::Samplerate => d.audio.samplerate.to_string(),
            Column::Mode => d.audio.mode.clone(),
            Column::Encoder => d.audio.encoder.clone(),
            Column::Duration => text::duration(d.audio.ms),
            Column::Size => text::thousands(d.size),
            Column::TagSize => text::thousands(d.tag_size),
            Column::Tags => tags::TAG_NAMES.iter().zip(d.tags).filter(|(_, on)| *on).map(|(n, _)| *n).collect::<Vec<_>>().join(", "),
        }
    }

    pub fn sort_by(&mut self, col: usize) {
        self.finish_edit();
        self.editor = None;
        let up = !matches!(self.sort, Some((c, true)) if c == col);
        let Some(c) = self.s.columns.get(col).cloned() else { return };
        self.reorder(up, |a, r| match c {
            Column::Skip => u8::from(r.skip).to_string(),
            Column::Vbr => u8::from(r.data.audio.vbr).to_string(),
            Column::Size => r.data.size.to_string(),
            Column::TagSize => r.data.tag_size.to_string(),
            Column::Duration => r.data.audio.ms.to_string(),
            _ => a.cell_text(r, &c),
        });
        self.sort = Some((col, up));
    }

    /// Sorts by a column of the list of excerpts; the second click turns the order round.
    pub fn sort_clips_by(&mut self, c: ClipColumn) {
        self.finish_edit();
        self.editor = None;
        let up = !matches!(self.clip_sort, Some((old, true)) if old == c);
        self.reorder(up, |a, r| {
            let mark = a.clips.get(&r.data.path);
            match c {
                // The first click brings the checked ones to the top.
                ClipColumn::On => u8::from(!a.clip_on(r)).to_string(),
                ClipColumn::Start => a.clip_window(r).0.to_string(),
                ClipColumn::Length => mark.and_then(|m| m.seconds).unwrap_or(a.s.clips.seconds).to_string(),
                ClipColumn::Total => r.data.audio.ms.to_string(),
                ClipColumn::Year => r.year().to_string(),
                ClipColumn::Field(f) => r.values[f].clone(),
                // The first click brings those to the top that have none.
                ClipColumn::Picture => r.picture_count().to_string(),
                ClipColumn::Facts => quiz::facts(&r.user).len().to_string(),
                ClipColumn::Source => r.data.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                ClipColumn::Target => match mark.and_then(|m| m.result.as_ref()) {
                    Some(Ok(p)) => p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    Some(Err(e)) => e.clone(),
                    None if a.s.clips.online => quiz::id_of(&r.data.user).ok().flatten().unwrap_or_default(),
                    None => String::new(),
                },
            }
        });
        self.clip_sort = Some((c, up));
    }

    fn reorder(&mut self, up: bool, key: impl Fn(&App, &Row) -> String) {
        let rows = std::mem::take(&mut self.rows);
        let mut keyed: Vec<(String, Row)> = rows.into_iter().map(|r| (key(self, &r), r)).collect();
        keyed.sort_by(|a, b| if up { natural(&a.0, &b.0) } else { natural(&b.0, &a.0) });
        self.rows = keyed.into_iter().map(|(_, r)| r).collect();
        self.selected.clear();
        // Both lists show the same rows, but only one of them was sorted.
        self.sort = None;
        self.clip_sort = None;
        self.number_rows();
    }

    pub fn move_row(&mut self, down: bool) {
        self.finish_edit();
        self.editor = None;
        let a = self.cursor.0;
        let b = if down { a + 1 } else { a.wrapping_sub(1) };
        if a < self.rows.len() && b < self.rows.len() {
            self.rows.swap(a, b);
            self.cursor.0 = b;
            self.selected = BTreeSet::from([b]);
            self.scroll_to = Some(b);
            self.number_rows();
        }
    }

    pub fn remove_rows(&mut self) {
        self.finish_edit();
        self.editor = None;
        let gone: HashSet<usize> = self.chosen().into_iter().collect();
        let mut i = 0;
        self.rows.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        self.selected.clear();
        self.cursor.0 = self.cursor.0.min(self.rows.len().saturating_sub(1));
        self.number_rows();
    }

    fn trash_rows(&mut self) {
        let mut done = BTreeSet::new();
        let mut gone = HashSet::new();
        for i in self.chosen() {
            let p = self.rows[i].data.path.clone();
            match files::trash(&p) {
                Ok(()) => {
                    done.insert(i);
                    gone.insert(p);
                }
                Err(e) => self.note(format!("{}: {e}", p.display())),
            }
        }
        self.status = format!("{} {}", done.len(), tr("Dateien in den Papierkorb gelegt", "files moved to the trash"));
        if !done.is_empty() {
            self.selected = done;
            self.remove_rows();
            if self.s.library_follow {
                self.lib.remove(&gone);
            }
        }
    }

    /// Skips rows whose name is already right and whose tags are unchanged.
    pub fn ignore_correct(&mut self) {
        let s = self.s.clone();
        let mut n = 0;
        for r in &mut self.rows {
            if !r.skip && !r.tags_changed() && new_path(r, &s).is_none_or(|p| p == r.data.path) {
                r.skip = true;
                n += 1;
            }
        }
        self.number_rows();
        self.status = format!("{n} {}", tr("Zeilen sind schon richtig und werden übergangen", "rows are correct already and will be skipped"));
    }

    pub fn change_case(&mut self, case: text::Case) {
        let Some(Column::Field(f)) = self.s.columns.get(self.cursor.1).cloned() else {
            self.status = tr("Bitte zuerst eine Zelle mit Text anklicken.", "Please click a cell with text first.").into();
            return;
        };
        for i in self.chosen() {
            let v = text::change_case(&self.rows[i].values[f], case, &self.s.case);
            self.rows[i].values[f] = v;
            self.rows[i].result = None;
        }
    }

    pub fn fill_selection(&mut self) {
        let (row, col) = self.cursor;
        let (Some(Column::Field(f)), Some(r)) = (self.s.columns.get(col).cloned(), self.rows.get(row)) else { return };
        let v = r.values[f].clone();
        for i in self.chosen() {
            self.rows[i].values[f] = v.clone();
            self.rows[i].result = None;
        }
    }

    // ---------------------------------------------------- editor

    pub fn open_editor(&mut self, row: usize, tab: usize) {
        self.finish_edit();
        let Some(r) = self.rows.get(row) else { return };
        let pics = r.pics.as_ref().map_or_else(|| tags::read_pictures(&r.data.path), |c| c.pictures(&r.data.path));
        let (pics, mut error) = match pics {
            Ok(p) => (p, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let sides = tags::sides(&r.data.path).unwrap_or_else(|e| {
            error = Some(e);
            Vec::new()
        });
        let people = fields::by_code("IP").map(|i| tags::text_to_people(&r.values[i])).unwrap_or_default();
        self.editor = Some(TagEditor { row, tab, values: r.values.clone(), user: r.user.clone(), pics, pics_changed: false, people, sides, picked: r.picked.clone(), only_different: false, error });
        self.cursor.0 = row;
        self.selected = BTreeSet::from([row]);
        self.scroll_to = Some(row);
        self.textures.retain(|k, _| !k.starts_with("editor"));
    }

    /// Puts the editor's values into the list. They reach the file with "Update".
    pub fn keep_editor(&mut self) {
        let Some(e) = &mut self.editor else { return };
        if let Some(i) = fields::by_code("IP") {
            let now = tags::people_to_text(&e.people);
            if tags::text_to_people(&e.values[i]) != e.people {
                e.values[i] = now;
            }
        }
        let Some(r) = self.rows.get_mut(e.row) else { return };
        let user: Vec<_> = e.user.iter().filter(|(k, v)| !k.trim().is_empty() && !v.is_empty()).cloned().collect();
        if r.values != e.values || r.user != user || r.picked != e.picked || e.pics_changed {
            r.result = None;
        }
        r.values = e.values.clone();
        r.user = user;
        r.picked = e.picked.clone();
        if e.pics_changed {
            r.pics = Some(PicChange::Replace(e.pics.clone()));
        }
    }

    // ---------------------------------------------------- lyrics and pictures in bulk

    pub fn export_pictures(&mut self) {
        let mut n = 0;
        for i in self.active() {
            let path = self.rows[i].data.path.clone();
            match tags::read_pictures(&path) {
                Ok(list) => {
                    for (k, p) in list.iter().enumerate() {
                        let ext = match p.mime.as_str() {
                            "image/png" => "png",
                            "image/gif" => "gif",
                            "image/bmp" => "bmp",
                            "image/webp" => "webp",
                            _ => "jpg",
                        };
                        let number = if k == 0 { String::new() } else { format!(" ({})", k + 1) };
                        let to = path.with_file_name(format!("{}{number}.{ext}", vars::stem(&path)));
                        n += usize::from(self.write_new(&to, &p.data));
                    }
                }
                Err(e) => self.note(format!("{}: {e}", path.display())),
            }
        }
        self.status = format!("{n} {}", tr("Bilder neben die Musik gespeichert", "pictures saved next to the music"));
    }

    pub fn export_lyrics(&mut self) {
        let mut n = 0;
        for i in self.active() {
            let text = self.rows[i].values[fields::LYRICS].clone();
            if !text.is_empty() {
                let to = self.rows[i].data.path.with_extension("txt");
                n += usize::from(self.write_new(&to, text.as_bytes()));
            }
        }
        self.status = format!("{n} {}", tr("Liedtexte neben die Musik gespeichert", "lyrics saved next to the music"));
    }

    /// Writes only if there is no such file yet.
    fn write_new(&mut self, to: &Path, data: &[u8]) -> bool {
        use std::io::Write;
        let done = std::fs::File::options().write(true).create_new(true).open(to).and_then(|mut f| f.write_all(data));
        if let Err(e) = &done {
            self.note(format!("{}: {e}", to.display()));
        }
        done.is_ok()
    }

    pub fn clear_everywhere(&mut self, pictures: bool) {
        for i in self.active() {
            let r = &mut self.rows[i];
            if pictures {
                if r.data.pictures > 0 || r.pics.is_some() {
                    r.pics = Some(PicChange::Replace(Vec::new()));
                }
            } else {
                r.values[fields::LYRICS].clear();
            }
            r.result = None;
        }
        self.status = tr("Vorgemerkt. „Aktualisieren“ schreibt es in die Dateien.", "Noted. \"Update\" writes it to the files.").into();
    }

    // ---------------------------------------------------- export

    pub fn entries(&self, rows: &[usize]) -> Vec<crate::lists::Entry> {
        rows.iter()
            .map(|&i| {
                let r = &self.rows[i];
                crate::lists::Entry {
                    path: r.data.path.clone(),
                    seconds: r.data.audio.ms / 1000,
                    label: vars::expand(&self.s.playlist_label, &source(r, &self.s), None),
                }
            })
            .collect()
    }

    pub fn library_entries(&self) -> Vec<crate::lists::Entry> {
        self.libs
            .shown
            .iter()
            .filter_map(|&i| self.lib.files.get(i))
            .map(|f| crate::lists::Entry {
                path: f.path.clone(),
                seconds: f.audio.ms / 1000,
                label: vars::expand(&self.s.playlist_label, &plain_source(f, &self.s), None),
            })
            .collect()
    }

    pub fn save_playlist(&mut self, list: &[crate::lists::Entry]) {
        let Some(path) = rfd::FileDialog::new()
            .set_directory(&self.s.folder)
            .set_file_name("Playlist.m3u8")
            .add_filter("M3U", &["m3u8", "m3u"])
            .add_filter("PLS", &["pls"])
            .save_file()
        else {
            return;
        };
        let base = path.parent().filter(|_| self.s.playlist_relative);
        let text = if tags::extension(&path) == "pls" { crate::lists::pls(list, base) } else { crate::lists::m3u(list, base, self.s.playlist_extended) };
        self.save_text(&path, &text);
    }

    pub fn save_text(&mut self, path: &Path, text: &str) {
        self.status = match std::fs::write(path, text) {
            Ok(()) => format!("{}: {}", tr("Gespeichert", "Saved"), path.display()),
            Err(e) => format!("{}: {e}", tr("Nicht gespeichert", "Not saved")),
        };
    }

    pub fn table(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let cols: Vec<&Column> = self.s.columns.iter().filter(|c| !matches!(c, Column::Skip | Column::Result | Column::NewName)).collect();
        let text = |r: &Row, c: &Column| match c {
            Column::Vbr => if r.data.audio.vbr { "VBR" } else { "" }.to_string(),
            _ => self.cell_text(r, c),
        };
        let rows = self.active().into_iter().map(|i| cols.iter().map(|c| text(&self.rows[i], c)).collect()).collect();
        (cols.iter().map(|c| c.title().to_string()).collect(), rows)
    }

    pub fn load_csv(&mut self, path: &Path) {
        let text = match std::fs::read(path) {
            Ok(b) => String::from_utf8(b).unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect()),
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        let mut rows = crate::lists::read_csv(&text, ';', '"');
        if rows.is_empty() {
            self.status = tr("Die Datei ist leer.", "The file is empty.").into();
            return;
        }
        let head = rows.remove(0);
        let map = head
            .iter()
            .map(|h| fields::FIELDS.iter().position(|f| f.de == h || f.en == h || f.code.eq_ignore_ascii_case(h)).or_else(|| fields::by_key(h)))
            .collect();
        self.dialog = Some(Dialog::Import { head, rows, map });
    }

    /// Lines are matched by file name if the table has one, otherwise by order.
    pub fn import_csv(&mut self, head: &[String], rows: &[Vec<String>], map: &[Option<usize>]) {
        let names = head.iter().position(|h| [tr("Dateiname", "Filename"), "Dateiname", "Filename"].contains(&h.as_str()));
        let active = self.active();
        let mut n = 0;
        for (k, line) in rows.iter().enumerate() {
            let target = match names {
                Some(c) => line.get(c).and_then(|name| {
                    active.iter().copied().find(|&i| self.rows[i].data.path.file_name().is_some_and(|f| f.to_string_lossy() == name.as_str()))
                }),
                None => active.get(k).copied(),
            };
            let Some(i) = target else { continue };
            for (cell, field) in line.iter().zip(map) {
                if let Some(f) = field {
                    self.rows[i].values[*f] = cell.clone();
                }
            }
            self.rows[i].result = None;
            n += 1;
        }
        self.status = format!("{n} {}", tr("Zeilen aus der Tabelle übernommen, noch nicht gespeichert", "rows taken from the table, not saved yet"));
    }

    // ---------------------------------------------------- online

    pub fn online_search(&mut self, ctx: &egui::Context) {
        let (a, b) = (self.online.artist.clone(), self.online.album.clone());
        if a.trim().is_empty() && b.trim().is_empty() {
            self.online.message = tr("Bitte Künstler oder Album eintragen.", "Please enter an artist or album.").into();
            return;
        }
        let (limit, score) = (self.s.mb_limit, self.s.mb_score);
        self.online.releases.clear();
        self.online.chosen = None;
        self.online.loaded = None;
        self.online.cover = None;
        self.online.message.clear();
        self.net = Some(start(ctx, tr("Suche läuft", "Searching"), move |w| w.send(Msg::Releases(online::search(&a, &b, limit, score)))));
    }

    pub fn online_load(&mut self, ctx: &egui::Context, n: usize) {
        let Some(r) = self.online.releases.get(n) else { return };
        let id = r.id.clone();
        self.online.chosen = Some(n);
        self.online.loaded = None;
        self.online.cover = None;
        self.textures.remove("online");
        self.net = Some(start(ctx, tr("Album wird geladen", "Loading album"), move |w| {
            w.send(Msg::AlbumLoaded(Box::new(online::album(&id))));
            if !w.cancelled() {
                let c = online::cover(&id);
                w.send(Msg::Cover(id, c));
            }
        }));
    }

    pub fn online_apply(&mut self) {
        let Some(a) = self.online.loaded.clone() else { return };
        let mut cover = None;
        if let (true, Some(c)) = (self.online.using.cover, &self.online.cover) {
            match cover::prepare(c.clone(), self.s.cover_max) {
                Ok(p) => cover = Some(p),
                Err(e) => self.note(format!("{}: {e}", tr("Bild nicht lesbar", "Picture not readable"))),
            }
        }
        let u = &self.online.using;
        let discs = a.songs.iter().map(|s| s.disc).max().unwrap_or(1);
        let credits = tags::people_to_text(&a.credits);
        let active = self.active();
        for (&i, song) in active.iter().zip(&a.songs) {
            let total = a.songs.iter().filter(|s| s.disc == song.disc).count();
            let r = &mut self.rows[i];
            let mut set = |on: bool, f: usize, v: String| {
                if on && !v.is_empty() {
                    r.values[f] = v;
                }
            };
            set(u.artist, fields::ARTIST, song.artist.clone());
            set(u.artist, fields::ALBUM_ARTIST, a.release.artist.clone());
            set(u.album, fields::ALBUM, a.release.title.clone());
            set(u.year, fields::YEAR, a.release.date.chars().take(4).collect());
            set(u.track, fields::TRACK, text::pad_number(&format!("{}/{total}", song.number), &self.s.pad_tags));
            set(u.track && discs > 1, fields::DISC, format!("{}/{discs}", song.disc));
            set(u.title, fields::TITLE, song.title.clone());
            set(u.composer, fields::COMPOSER, song.composer.clone());
            set(u.publisher, fields::PUBLISHER, a.release.label.clone());
            if let Some(ip) = fields::by_code("IP") {
                set(u.credits, ip, credits.clone());
            }
            if let Some(c) = &cover {
                r.pics = Some(PicChange::Swap(c.clone()));
            }
            r.result = None;
        }
        self.status = format!("{} {}", active.len().min(a.songs.len()), tr("Zeilen ausgefüllt, noch nicht gespeichert", "rows filled in, not saved yet"));
    }

    /// Collects what is known about a song: records it is on, and an article.
    pub fn look_up(&mut self, ctx: &egui::Context, row: usize) {
        self.finish_edit();
        let Some(r) = self.rows.get(row) else { return };
        let (artist, title) = (r.values[fields::ARTIST].clone(), r.values[fields::TITLE].clone());
        let (path, known) = (r.data.path.clone(), r.year().parse::<u32>().ok());
        let words = online::words(&artist, &title);
        let mut l = Lookup { path: path.clone(), words, records: None, article: None, facts: quiz::facts(&r.user), back: None };
        if let Some(old) = self.net.take() {
            old.cancel.store(true, Ordering::Relaxed);
        }
        if artist.trim().is_empty() || title.trim().is_empty() {
            let e = tr("Dafür müssen Titel und Künstler ausgefüllt sein.", "This needs a title and an artist.").to_string();
            l.article = Some(Err(e.clone()));
            l.records = Some(Err(e));
        } else {
            let languages = if self.s.english { ["en", "de"] } else { ["de", "en"] };
            self.net = Some(start(ctx, tr("Lied wird nachgeschlagen", "Looking up the song"), move |w| {
                let mut found = Ok(None);
                for l in languages {
                    if w.cancelled() {
                        return;
                    }
                    found = online::article(&artist, &title, l);
                    if !matches!(found, Ok(None)) {
                        break;
                    }
                }
                let told = found.as_ref().ok().and_then(|a| a.as_ref()?.year());
                w.send(Msg::Article(path.clone(), found));
                if !w.cancelled() {
                    let mut hints: Vec<u32> = told.into_iter().chain(known).collect();
                    hints.dedup();
                    let list = online::appearances(&artist, &title, &hints, || !w.cancelled());
                    w.send(Msg::Records(path, list));
                }
            }));
        }
        self.dialog = Some(Dialog::Lookup(Box::new(l)));
    }

    // ---------------------------------------------------- organise

    pub fn plan(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let s = self.s.clone();
        let filter = match Filter::new(if s.filter_on { &s.filters } else { &[] }) {
            Ok(f) => f,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        self.plans.clear();
        self.job = Some(start(ctx, tr("Struktur planen", "Planning structure"), move |w| {
            let o = &s.restructure;
            let mut plans = Vec::new();
            let list = collect(&s.folder, s.sub_folders, s.file_type, &s.mask);
            let errors = read_all(&w, &list, |files| {
                for f in files.iter().filter(|f| filter.matches(&plain_source(f, &s))) {
                    let name = ForName { illegal: &s.illegal, pad: &s.pad_name };
                    let raw = text::IllegalRules { how: text::Illegal::Replace, with: "_".into() };
                    let name = if o.fix_illegal { name } else { ForName { illegal: &raw, pad: &s.pad_name } };
                    let levels = o.levels.iter().filter(|l| !l.trim().is_empty()).map(|l| {
                        // A slash typed into a level is not a folder of its own.
                        text::clean_name(&vars::expand(l, &plain_source(f, &s), Some(&name)), name.illegal)
                    });
                    plans.push(Plan::new(&f.path, levels.collect()));
                }
            });
            errors.into_iter().for_each(|e| w.send(Msg::Note(e)));
            if !o.case_sensitive {
                files::unify_case(&mut plans);
            }
            plans.sort_by(|a, b| natural(&a.folders.join("/"), &b.folders.join("/")).then_with(|| natural(&a.from.to_string_lossy(), &b.from.to_string_lossy())));
            w.send(Msg::Plans(plans));
        }));
    }

    fn restructure(&mut self, ctx: &egui::Context) {
        let (plans, o) = (self.plans.clone(), self.s.restructure.clone());
        self.job = Some(start(ctx, tr("Dateien einsortieren", "Sorting files"), move |w| {
            let total = plans.len();
            let log = files::carry_out(&plans, &o, |n| w.step(n, total));
            w.send(Msg::Restructured(log));
        }));
    }

    pub fn find_duplicates(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let s = self.s.clone();
        self.dup = DupState { target: self.dup.target.clone(), ..Default::default() };
        self.job = Some(start(ctx, tr("Doppelte suchen", "Finding duplicates"), move |w| {
            let list = collect(&s.folder, s.sub_folders, s.file_type, &s.mask);
            let mut all = Vec::new();
            let errors = read_all(&w, &list, |f| all.extend(f));
            errors.into_iter().for_each(|e| w.send(Msg::Note(e)));
            let total = all.len();
            let groups = dup::find(&all, &s.duplicates, |n| w.step(n, total));
            w.send(Msg::Duplicates(all, groups));
        }));
    }

    /// Deals with the marked duplicates: into the trash, or into a folder.
    pub fn duplicates_away(&mut self, to: Option<files::Action>) {
        let mut n = 0;
        let mut gone = HashSet::new();
        for i in 0..self.dup.files.len() {
            if !self.dup.marked[i] || self.dup.gone.contains(&i) {
                continue;
            }
            let p = self.dup.files[i].path.clone();
            let result = match to {
                None => files::trash(&p),
                Some(a) => files::place(&p, &self.dup.target.join(p.file_name().unwrap_or_default()), a, false),
            };
            match result {
                Ok(()) => {
                    n += 1;
                    if to != Some(files::Action::Copy) {
                        self.dup.gone.insert(i);
                        gone.insert(p);
                    }
                }
                Err(e) => self.note(format!("{}: {e}", p.display())),
            }
        }
        self.rows.retain(|r| !gone.contains(&r.data.path));
        self.selected.clear();
        if self.s.library_follow && !gone.is_empty() {
            self.lib.remove(&gone);
        }
        self.status = format!("{n} {}", tr("Dateien bearbeitet", "files processed"));
    }

    // ---------------------------------------------------- library

    pub fn library_import(&mut self, ctx: &egui::Context, folder: PathBuf) {
        if self.busy() {
            return;
        }
        let known = self.lib.known();
        self.libs.import_folder = folder.clone();
        self.job = Some(start(ctx, tr("In die Bibliothek aufnehmen", "Adding to the library"), move |w| {
            let mut list = collect(&folder, true, 0, "");
            list.retain(|p| !library::is_unchanged(p, &known));
            let errors = read_all(&w, &list, |f| w.send(Msg::Imported(f)));
            errors.into_iter().for_each(|e| w.send(Msg::Note(e)));
        }));
    }

    pub fn library_clean(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let list: Vec<PathBuf> = self.lib.files.iter().map(|f| f.path.clone()).collect();
        self.job = Some(start(ctx, tr("Fehlende Dateien suchen", "Finding missing files"), move |w| {
            let total = list.len();
            let mut gone = HashSet::new();
            for (n, p) in list.into_iter().enumerate() {
                if !w.step(n, total) {
                    return;
                }
                // Files on a disk that is not connected are not "missing".
                let near = p.parent().and_then(Path::parent).is_some_and(Path::is_dir);
                if near && !p.exists() {
                    gone.insert(p);
                }
            }
            w.send(Msg::Missing(gone));
        }));
    }

    pub fn library_chosen(&self) -> Vec<PathBuf> {
        self.libs.selected.iter().filter_map(|&n| self.libs.shown.get(n)).filter_map(|&i| self.lib.files.get(i)).map(|f| f.path.clone()).collect()
    }

    fn library_trash(&mut self) {
        let mut gone = HashSet::new();
        for p in self.library_chosen() {
            match files::trash(&p) {
                Ok(()) => {
                    gone.insert(p);
                }
                Err(e) => self.note(format!("{}: {e}", p.display())),
            }
        }
        self.status = format!("{} {}", gone.len(), tr("Dateien in den Papierkorb gelegt", "files moved to the trash"));
        self.rows.retain(|r| !gone.contains(&r.data.path));
        self.lib.remove(&gone);
        self.libs.selected.clear();
    }

    /// Works out which library files are shown right now.
    pub fn library_view(&mut self) {
        let l = &mut self.libs;
        let key = format!("{:?}|{:?}|{:?}|{}|{:?}|{}|{:?}", l.view, l.branch, l.playlist, l.search, l.rules, l.use_rules, l.sort);
        if l.tree_for != Some((self.lib.version, l.view, self.s.english)) {
            let view = View::ALL[l.view];
            let mut tree: HashMap<String, HashSet<String>> = HashMap::new();
            for f in &self.lib.files {
                let mut p = view.path(f).into_iter();
                let children = tree.entry(p.next().unwrap_or_default()).or_default();
                children.extend(p.next());
            }
            l.tree = tree.into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect();
            l.tree.sort_by(|a, b| natural(&a.0, &b.0));
            l.tree.iter_mut().for_each(|t| t.1.sort_by(|a, b| natural(a, b)));
            l.tree_for = Some((self.lib.version, l.view, self.s.english));
        }
        if l.shown_for.as_ref() == Some(&(self.lib.version, key.clone())) {
            return;
        }
        let filter = Filter::new(if l.use_rules { &l.rules } else { &[] });
        let words: Vec<String> = l.search.to_lowercase().split_whitespace().map(str::to_string).collect();
        let view = View::ALL[l.view];
        let playlist: Option<HashMap<&PathBuf, usize>> =
            l.playlist.and_then(|p| self.lib.playlists.get(p)).map(|p| p.files.iter().enumerate().map(|(i, f)| (f, i)).collect());
        let mut shown: Vec<usize> = Vec::new();
        for (i, f) in self.lib.files.iter().enumerate() {
            let inside = match &playlist {
                Some(p) => p.contains_key(&f.path),
                None => l.branch.is_empty() || view.path(f).starts_with(&l.branch),
            };
            if !inside {
                continue;
            }
            let hay = || format!("{} {} {} {}", f.values[fields::ARTIST], f.values[fields::TITLE], f.values[fields::ALBUM], f.path.display()).to_lowercase();
            if !words.is_empty() && !{ let h = hay(); words.iter().all(|w| h.contains(w.as_str())) } {
                continue;
            }
            if filter.as_ref().is_ok_and(|x| x.matches(&plain_source(f, &self.s))) {
                shown.push(i);
            }
        }
        if let Err(e) = &filter {
            self.status = format!("{}: {e}", tr("Filter fehlerhaft", "Filter is not valid"));
        }
        if let (Some(p), 0) = (&playlist, l.sort.0) {
            shown.sort_by_key(|&i| p.get(&self.lib.files[i].path).copied());
        } else {
            let (col, up) = l.sort;
            let key = |i: usize| {
                let f = &self.lib.files[i];
                match col {
                    9 => f.audio.ms.to_string(),
                    10 => f.size.to_string(),
                    _ => library_cell(f, col),
                }
            };
            let mut keyed: Vec<(String, usize)> = shown.iter().map(|&i| (key(i), i)).collect();
            keyed.sort_by(|a, b| if up { natural(&a.0, &b.0) } else { natural(&b.0, &a.0) });
            shown = keyed.into_iter().map(|k| k.1).collect();
        }
        l.shown = shown;
        l.selected.clear();
        l.shown_for = Some((self.lib.version, key));
    }

    // ---------------------------------------------------- conversion

    pub fn convert(&mut self, ctx: &egui::Context, preset: convert::Preset, folder: Option<PathBuf>, queue: Vec<PathBuf>) {
        let (after, ws) = (self.s.source_after, self.s.write_settings());
        self.job = Some(start(ctx, tr("Umwandeln", "Converting"), move |w| {
            let total = queue.len();
            for (n, p) in queue.into_iter().enumerate() {
                if !w.step(n, total) {
                    break;
                }
                let r = convert::convert(&p, &preset, folder.as_deref(), after, &ws);
                w.send(Msg::Converted(p, r));
            }
        }));
    }

    // ---------------------------------------------------- excerpts

    pub fn clip_on(&self, row: &Row) -> bool {
        self.clips.get(&row.data.path).is_some_and(|m| m.on)
    }

    /// The songs checked for excerpts.
    pub fn checked(&self) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| self.clip_on(&self.rows[i])).collect()
    }

    /// Checked songs with a start or length of their own.
    pub fn own_times(&self) -> usize {
        self.rows.iter().filter_map(|r| self.clips.get(&r.data.path)).filter(|m| m.on && m.has_times()).count()
    }

    /// The general start and length count again for the checked songs.
    pub fn forget_times(&mut self) {
        for r in &self.rows {
            if let Some(m) = self.clips.get_mut(&r.data.path).filter(|m| m.on) {
                (m.start, m.seconds) = (None, None);
            }
        }
        self.clips_changed = true;
    }

    /// Checks or unchecks a song. With `range`, all songs from the last one to this one get the state of the last one.
    pub fn mark_clip(&mut self, row: usize, range: bool) {
        let path = self.rows[row].data.path.clone();
        let from = self.clip_anchor.as_ref().filter(|_| range).and_then(|p| self.rows.iter().position(|r| r.data.path == *p));
        let on = self.clip_on(&self.rows[from.unwrap_or(row)]) != from.is_none();
        let from = from.unwrap_or(row);
        for r in &self.rows[from.min(row)..=from.max(row)] {
            self.clips.entry(r.data.path.clone()).or_default().on = on;
        }
        self.clip_anchor = Some(path);
    }

    pub fn mark_clips(&mut self, on: bool) {
        self.clip_anchor = None;
        for r in &self.rows {
            self.clips.entry(r.data.path.clone()).or_default().on = on;
        }
    }

    /// Fills empty film fields from album names. Nothing is written to the files yet.
    pub fn films_from_albums(&mut self) {
        let mut n = 0;
        for r in self.rows.iter_mut().filter(|r| r.values[fields::FILM].trim().is_empty()) {
            if let Some(f) = clip::film_from(&r.values[fields::ALBUM], &r.values[fields::GENRE]) {
                r.values[fields::FILM] = f;
                r.result = None;
                n += 1;
            }
        }
        self.status = format!("{n} {}", tr("Filme oder Serien am Albumnamen erkannt, bitte prüfen", "films or series recognised by the album name, please check"));
    }

    /// Where the excerpt of this row starts and how long it is, in seconds.
    pub fn clip_window(&self, row: &Row) -> (f64, f64) {
        let own = self.clips.get(&row.data.path);
        let start = own.and_then(|m| m.start).unwrap_or(self.s.clips.start);
        let seconds = own.and_then(|m| m.seconds).unwrap_or(self.s.clips.seconds);
        clip::window(row.data.audio.ms, start, seconds)
    }

    /// Makes an excerpt of every checked row, with the values as they are on screen.
    pub fn make_clips(&mut self, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let o = self.s.clips.clone();
        let Some(preset) = clip::chosen(&self.s.presets, &o).cloned() else { return };
        self.player = None;
        struct Work {
            path: PathBuf,
            window: (f64, f64),
            values: Vec<String>,
            user: Vec<(String, String)>,
            pics: Option<PicChange>,
            has_pictures: bool,
            year: String,
        }
        let work: Vec<Work> = self
            .rows
            .iter()
            .filter(|r| self.clip_on(r))
            .map(|r| Work {
                path: r.data.path.clone(),
                window: self.clip_window(r),
                values: r.values.clone(),
                user: r.user.clone(),
                pics: r.pics.clone(),
                has_pictures: r.data.pictures > 0,
                year: r.year().to_string(),
            })
            .collect();
        for w in &work {
            self.clips.entry(w.path.clone()).or_default().result = None;
        }
        let (illegal, ws) = (self.s.illegal.clone(), self.s.write_settings());
        self.job = Some(start(ctx, tr("Ausschnitte erstellen", "Making excerpts"), move |w| {
            let total = work.len();
            let mut number = clip::next_number(&o.folder);
            let mut cards = Vec::new();
            let mut facts = Vec::new();
            // The marks as they are in the files now. A copied file has brought its mark along.
            let ids: Vec<Result<Option<String>, String>> = if o.online { work.iter().map(|x| quiz::id_of(&tags::read(&x.path)?.user)).collect() } else { Vec::new() };
            let twins = quiz::twins(&ids.iter().map(|i| i.clone().ok().flatten()).collect::<Vec<_>>());
            let names: Vec<String> = work.iter().map(|x| x.path.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();
            let listed = if o.online { quiz::listed(&o.folder) } else { HashMap::new() };
            for (n, x) in work.into_iter().enumerate() {
                if !w.step(n, total) {
                    break;
                }
                let pictures = || match &x.pics {
                    Some(p) => p.pictures(&x.path).map(Some),
                    None if x.has_pictures => tags::read_pictures(&x.path).map(Some),
                    None => Ok(None),
                };
                if o.online {
                    let mut made = || -> Result<PathBuf, String> {
                        let id = match &ids[n] {
                            Err(e) => return Err(e.clone()),
                            Ok(id) => id.clone(),
                        };
                        if let Some(other) = twins[n] {
                            let t = tr("Die Kennung ist doppelt, auch in", "The mark is used twice, also in");
                            let what = tr("Bitte nur eine der beiden Dateien ankreuzen.", "Please check only one of the two files.");
                            return Err(format!("{t} „{}“. {what}", names[other]));
                        }
                        let v = &x.values;
                        let mut row = quiz::song_row("", &v[fields::ARTIST], &v[fields::TITLE], &x.year, &v[fields::GENRE], &v[fields::FILM], &x.path)?;
                        if let Some(old) = id.as_ref().and_then(|id| listed.get(id)).filter(|old| quiz::is_other_song(old, &row)) {
                            let t = tr("Die Kennung gehört in songs.csv schon zu einem anderen Lied:", "In songs.csv the mark already belongs to another song:");
                            return Err(format!("{t} {} – {} ({})", old[1], old[2], old[5]));
                        }
                        quiz::fact_rows("", &x.user)?;
                        let pictures = pictures()?.unwrap_or_default();
                        let cover = pictures.iter().find(|p| p.kind == cover::FRONT).or(pictures.first());
                        let cover = cover.map(|p| cover::prepare(p.data.clone(), quiz::COVER)).transpose()?;
                        let id = match id {
                            Some(id) => id,
                            None => {
                                let (id, data) = quiz::give_id(&x.path, &ws)?;
                                w.send(Msg::Marked(Box::new(data)));
                                id
                            }
                        };
                        let (start, len) = x.window;
                        let clip = clip::make(&clip::Job { source: &x.path, start, len, fade: o.fade, preset: &preset, folder: &o.folder, name: &id, replace: true, tags: None }, &ws)?;
                        if let Some(c) = cover {
                            crate::library::write_safely(&o.folder.join(format!("{id}.jpg")), &c.data).map_err(|e| e.to_string())?;
                        }
                        facts.extend(quiz::fact_rows(&id, &x.user)?);
                        row[0] = id;
                        cards.push(row);
                        Ok(clip)
                    };
                    let result = made();
                    w.send(Msg::Clipped(x.path, result));
                    continue;
                }
                let name = clip::name(number, &x.values[fields::ARTIST], &x.values[fields::TITLE], o.hidden_names, &illegal);
                let details = || -> Result<Changes, String> {
                    let mut fields: Vec<(usize, String)> = x.values.iter().cloned().enumerate().filter(|(_, v)| !v.is_empty()).collect();
                    if !x.year.is_empty() {
                        fields.retain(|f| f.0 != fields::YEAR);
                        fields.push((fields::YEAR, x.year.clone()));
                    }
                    let user = x.user.iter().filter(|(k, _)| !quiz::is_own(k)).cloned().collect();
                    Ok(Changes { fields, user, pictures: pictures()? })
                };
                let result = o.tags.then(details).transpose().and_then(|tags| {
                    let (start, len) = x.window;
                    clip::make(&clip::Job { source: &x.path, start, len, fade: o.fade, preset: &preset, folder: &o.folder, name: &name, replace: false, tags: tags.as_ref() }, &ws)
                });
                if let Ok(p) = &result {
                    let file = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    cards.push(vec![format!("{number:03}"), file, x.values[fields::TITLE].clone(), x.values[fields::ARTIST].clone(), x.year, x.values[fields::FILM].clone(), x.values[fields::GENRE].clone()]);
                    number += 1;
                }
                w.send(Msg::Clipped(x.path, result));
            }
            let mut status = format!("{} {} {total} {}", cards.len(), tr("von", "of"), tr("Ausschnitten erstellt", "excerpts made"));
            if (o.list || o.online) && !cards.is_empty() {
                let list = if o.online {
                    quiz::save_tables(&o.folder, &cards, &facts, files::trash)
                } else {
                    clip::add_to_list(&o.folder, &cards).map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned())
                };
                match list {
                    Ok(p) => status += &format!(", {}: {}", tr("Liste", "list"), p),
                    Err(e) => {
                        let text = format!("{}: {e}", tr("Liste nicht gespeichert", "List not saved"));
                        status += &format!(". {text}");
                        w.send(Msg::Note(text));
                    }
                }
            }
            w.send(Msg::Status(status));
        }));
    }

    /// Plays the excerpt of a row, or stops it if it is playing already.
    pub fn play_clip(&mut self, row: usize) {
        let Some(r) = self.rows.get(row) else { return };
        if self.player.take().is_some_and(|p| p.path == r.data.path) {
            return;
        }
        let (start, len) = self.clip_window(r);
        match clip::Player::start(&r.data.path, start, len) {
            Ok(p) => self.player = Some(p),
            Err(e) => self.status = format!("{}: {e}", tr("Lässt sich nicht abspielen", "Cannot be played")),
        }
    }

    // ---------------------------------------------------- messages

    pub fn receive(&mut self) {
        for main in [true, false] {
            let Some(job) = (if main { self.job.take() } else { self.net.take() }) else { continue };
            let mut job = job;
            let mut alive = true;
            // A limit per frame keeps the window responsive.
            for _ in 0..200 {
                match job.rx.try_recv() {
                    Ok(Msg::Progress(d, t)) => (job.done, job.total) = (d, t),
                    Ok(Msg::Doing(line, instead)) => {
                        if main {
                            self.trail.truncate(self.trail.len() - usize::from(instead && !self.trail.is_empty()));
                            // Nobody reads further back.
                            if self.trail.len() >= 2000 {
                                self.trail.drain(..1000);
                            }
                            self.trail.push(line.clone());
                        }
                        job.doing = Some((line.trim().to_string(), Instant::now()));
                    }
                    Ok(m) => self.handle(m),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        alive = false;
                        break;
                    }
                }
            }
            if alive {
                *(if main { &mut self.job } else { &mut self.net }) = Some(job);
            } else if main {
                self.job_done(job.title);
            }
        }
    }

    fn job_done(&mut self, title: &'static str) {
        let moves = std::mem::take(&mut self.renamed_now);
        let files = self.undo_now.take().filter(|u| !u.is_empty());
        if !moves.is_empty() || files.is_some() {
            self.keep_step(UndoStep { title, moves, files });
        }
        self.number_rows();
        if title == tr("Dateien lesen", "Reading files") {
            self.status = format!("{} {}", self.rows.len(), tr("Dateien gefunden", "files found"));
        } else if title == tr("Dateien aktualisieren", "Updating files") || title == tr("ID3 abgleichen", "Synchronising ID3") {
            let bad = self.rows.iter().filter(|r| matches!(r.result, Some(Err(_)))).count();
            let good = self.rows.iter().filter(|r| matches!(r.result, Some(Ok(_)))).count();
            self.status = format!("{good} {}", tr("Dateien aktualisiert", "files updated"));
            if bad > 0 {
                self.status += &format!(", {bad} {}", tr("mit Fehler (siehe Ergebnis)", "with errors (see Result)"));
            }
        } else if title == tr("In die Bibliothek aufnehmen", "Adding to the library") {
            self.status = format!("{} {}", self.lib.files.len(), tr("Titel in der Bibliothek", "tracks in the library"));
            self.save_all();
        }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Progress(..) | Msg::Doing(..) => {}
            Msg::Note(n) => self.note(n),
            Msg::Scanned(f) => {
                let before = self.rows.len();
                self.rows.extend(f.into_iter().map(Row::new));
                self.know_clips(before);
                self.number_rows();
                self.show_ideas(0, None);
            }
            Msg::Updated(i, result, moved) => {
                let Some(row) = self.rows.get_mut(i) else { return };
                let old = row.data.path.clone();
                match result {
                    Ok(data) => {
                        if self.s.library_follow {
                            self.lib.follow(&old, &data);
                        }
                        let (skip, check, extras) = (row.skip, row.check.take(), std::mem::take(&mut row.extras));
                        *row = Row::new(*data);
                        (row.skip, row.check, row.extras) = (skip, check, extras);
                        row.result = Some(Ok("OK".into()));
                    }
                    Err(e) => {
                        if let Some((_, new)) = &moved {
                            row.data.path = new.clone();
                        }
                        row.result = Some(Err(e.clone()));
                        self.note(format!("{}: {e}", old.display()));
                    }
                }
                if let Some((from, to)) = &moved {
                    self.clip_moved(from, to);
                    self.song_moved(from, to);
                    if let Some(Dialog::Check(v)) = &mut self.dialog {
                        v.paths.iter_mut().filter(|p| *p == from).for_each(|p| p.clone_from(to));
                    }
                }
                self.renamed_now.extend(moved);
                self.quick = None;
            }
            Msg::Restored(data) => {
                if self.s.library_follow {
                    let path = data.path.clone();
                    self.lib.follow(&path, &data);
                }
            }
            Msg::Duplicates(files, groups) => {
                self.dup.marked = dup::suggest(&files, &groups);
                self.status = format!("{} {}", groups.len(), tr("Gruppen mit doppelten Dateien", "sets of duplicate files"));
                self.dup.files = files;
                self.dup.groups = groups;
            }
            Msg::Plans(p) => {
                self.status = format!("{} {}", p.len(), tr("Dateien gefunden", "files found"));
                self.plans = p;
            }
            Msg::Restructured(log) => {
                let bad = log.iter().filter(|l| l.2.is_err()).count();
                self.status = format!("{} {}, {bad} {}", log.len() - bad, tr("Dateien einsortiert", "files sorted"), tr("mit Fehler", "with errors"));
                let moving = self.s.restructure.action == files::Action::Move;
                let mut undo = Vec::new();
                for (from, to, r) in log {
                    match r {
                        Ok(()) => {
                            if moving {
                                self.clip_moved(&from, &to);
                                if let Some(f) = self.lib.files.iter().find(|f| f.path == from).cloned() {
                                    self.lib.follow(&from, &FileData { path: to.clone(), ..f });
                                }
                                undo.push((from.clone(), to.clone()));
                            }
                            self.log.push(format!("{} → {}", from.display(), to.display()));
                        }
                        Err(e) => self.log.push(format!("{}: {e}", from.display())),
                    }
                }
                if !undo.is_empty() {
                    self.keep_step(UndoStep { title: tr("Dateien einsortieren", "Sorting files"), moves: undo, files: None });
                }
                self.log_unread = true;
                self.plans.clear();
                self.folders.clear();
                if moving {
                    self.rows.retain(|r| r.data.path.exists());
                    self.selected.clear();
                }
            }
            Msg::Converted(p, r) => {
                if let Err(e) = &r {
                    self.note(format!("{}: {e}", p.display()));
                }
                if let Some(Dialog::Convert(c)) = &mut self.dialog {
                    c.log.push((p, r));
                }
            }
            Msg::Clipped(p, r) => {
                if let Err(e) = &r {
                    self.note(format!("{}: {e}", p.display()));
                }
                let m = self.clips.entry(p).or_default();
                if r.is_ok() {
                    // Made again, it is the same excerpt, even if the general times are others by then.
                    m.start.get_or_insert(self.s.clips.start);
                    m.seconds.get_or_insert(self.s.clips.seconds);
                    self.clips_changed = true;
                }
                m.result = Some(r);
            }
            Msg::Marked(data) => {
                self.clips.entry(data.path.clone()).or_default().is_song(quiz::id_of(&data.user).ok().flatten());
                if let Some(row) = self.rows.iter_mut().find(|r| r.data.path == data.path) {
                    row.take_file(*data);
                }
                self.quick = None;
            }
            Msg::Status(t) => self.status = t,
            Msg::Imported(f) => self.lib.put(f),
            Msg::Missing(gone) => {
                self.status = format!("{} {}", gone.len(), tr("fehlende Dateien aus der Bibliothek entfernt", "missing files removed from the library"));
                if !gone.is_empty() {
                    self.lib.remove(&gone);
                }
            }
            Msg::Releases(r) => match r {
                Ok(list) => {
                    self.online.message = format!("{} {}", list.len(), tr("Treffer", "matches"));
                    self.online.releases = list;
                }
                Err(e) => self.online.message = format!("{}: {e}", tr("Keine Antwort", "No answer")),
            },
            Msg::AlbumLoaded(a) => match *a {
                Ok(a) => self.online.loaded = Some(a),
                Err(e) => self.online.message = format!("{}: {e}", tr("Keine Antwort", "No answer")),
            },
            Msg::Records(p, r) => {
                if let Some(Dialog::Lookup(l)) = self.dialog.as_mut().filter(|d| matches!(d, Dialog::Lookup(l) if l.path == p)) {
                    l.records = Some(r);
                }
            }
            Msg::Article(p, r) => {
                if let Some(Dialog::Lookup(l)) = self.dialog.as_mut().filter(|d| matches!(d, Dialog::Lookup(l) if l.path == p)) {
                    l.article = Some(r);
                }
            }
            Msg::Picture(p, link, r) => self.picture_loaded(p, &link, r),
            Msg::Checked(p, c, extras) => {
                if let Some(row) = self.rows.iter_mut().find(|r| r.data.path == p) {
                    if let Some(c) = c {
                        row.check = Some(*c);
                    }
                    for (which, e) in extras {
                        // An older proposal is better than none.
                        if !e.offers.is_empty() || row.offers(which).is_empty() {
                            row.extras[which] = Some(e);
                        } else if let Some(old) = &mut row.extras[which] {
                            old.searched |= e.searched;
                        }
                    }
                    self.show_ideas(0, Some(&p));
                }
            }
            Msg::Cover(id, c) => match c {
                Ok(c) if self.online.loaded.as_ref().is_some_and(|a| a.release.id == id) => self.online.cover = c,
                Ok(_) => {}
                Err(e) => self.online.message = format!("{}: {e}", tr("Titelbild nicht geladen", "Cover not loaded")),
            },
        }
    }

    // ---------------------------------------------------- pictures on screen

    /// Texture for a picture, made once and kept under `key`.
    pub fn texture(&mut self, ctx: &egui::Context, key: &str, data: &[u8]) -> Option<egui::TextureHandle> {
        if let Some(t) = self.textures.get(key) {
            return Some(t.clone());
        }
        let picture = image::load_from_memory(data).ok()?.thumbnail(600, 600).to_rgba8();
        let size = [picture.width() as usize, picture.height() as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, picture.as_raw());
        let t = ctx.load_texture(key, image, egui::TextureOptions::LINEAR);
        self.textures.insert(key.to_string(), t.clone());
        Some(t)
    }

    /// The cover the export would take: the front, or else the first picture.
    pub fn load_clip_cover(&mut self, ctx: &egui::Context, row: usize) {
        let r = &self.rows[row];
        let path = r.data.path.clone();
        let pics = r.pics.as_ref().map_or_else(|| tags::read_pictures(&path), |p| p.pictures(&path)).unwrap_or_default();
        self.textures.remove("clip");
        let data = pics.iter().find(|p| p.kind == cover::FRONT).or(pics.first()).map(|p| &p.data);
        self.clip_cover = Some((path, data.and_then(|d| self.texture(ctx, "clip", d))));
    }

    pub fn load_quick(&mut self, path: &Path) {
        if self.quick.as_ref().is_none_or(|(p, _)| p != path) {
            self.quick = Some((path.to_path_buf(), tags::read_pictures(path).unwrap_or_default()));
            self.textures.remove("quick");
        }
    }
}

pub fn library_file() -> PathBuf {
    settings::folder().join("library.json")
}

fn times_file() -> PathBuf {
    settings::folder().join("excerpts.json")
}

/// The columns of the library list.
pub fn library_cell(f: &FileData, col: usize) -> String {
    match col {
        0 => String::new(),
        1 => f.values[fields::ARTIST].clone(),
        2 => f.values[fields::TITLE].clone(),
        3 => f.values[fields::ALBUM].clone(),
        4 => f.values[fields::TRACK].clone(),
        5 => f.values[fields::GENRE].clone(),
        6 => f.values[fields::YEAR].clone(),
        7 => f.audio.mode.clone(),
        8 => f.audio.bitrate.to_string(),
        9 => text::duration(f.audio.ms),
        10 => text::thousands(f.size),
        11 => f.audio.encoder.clone(),
        _ => f.path.to_string_lossy().into_owned(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["10 b", "2 a", "02 c", "Ä", "a"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["2 a", "02 c", "10 b", "a", "Ä"]);
    }

    #[test]
    fn names_and_changes() {
        let s = Settings::default();
        let mut r = Row::new(crate::vars::tests::sample());
        assert!(!r.tags_changed());
        assert_eq!(new_name(&r, &s), "01.Hells Bells.mp3");
        r.values[fields::TITLE] = "Neu".into();
        r.user = vec![("Fach".into(), "7".into())];
        let c = r.changes().unwrap();
        assert_eq!(c.fields, [(fields::TITLE, "Neu".to_string())]);
        assert_eq!(c.user, [("Regal".to_string(), String::new()), ("Fach".to_string(), "7".to_string())]);
        r.values[fields::TITLE].clear();
        r.values[fields::TRACK].clear();
        assert_eq!(new_path(&r, &s), None);
        r.name = Some("Von Hand".into());
        assert_eq!(new_name(&r, &s), "Von Hand.mp3");
    }

    #[test]
    fn details_of_the_original_replace_those_of_a_sampler() {
        let mut d = crate::vars::tests::sample();
        for (f, v) in [(fields::ALBUM, "Hits"), (fields::YEAR, "2004"), (fields::ORIGINAL_YEAR, ""), (fields::TRACK, "14/40"), (fields::DISC, ""), (fields::ALBUM_ARTIST, "Various Artists")] {
            d.values[f] = v.into();
        }
        let mut r = Row::new(d);
        r.take_year("1982");
        assert_eq!([&r.values[fields::YEAR], &r.values[fields::ORIGINAL_YEAR]], ["2004", "1982"]);
        let a = online::Appearance { title: "Platte".into(), artist: "Band".into(), date: "1983-06-08".into(), track: Some((3, 10)), disc: 1, ..Default::default() };
        r.take_record(&a);
        let now = [fields::ALBUM, fields::YEAR, fields::ORIGINAL_YEAR, fields::TRACK, fields::DISC, fields::ALBUM_ARTIST].map(|f| r.values[f].as_str());
        assert_eq!(now, ["Platte", "1983", "1982", "3/10", "", "Band"]);
        assert_eq!(r.year(), "1982");
        r.take_year("1981");
        assert_eq!(r.year(), "1981");
    }

    /// Application on a folder of its own, without the settings of this computer.
    pub fn app_in(dir: &Path) -> (egui::Context, App) {
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, false, Some(dir.to_path_buf()));
        wait(&mut a);
        a.s = Settings { folder: dir.to_path_buf(), ..Default::default() };
        a.lib = Library::default();
        a.lib_error = None;
        a.clips.clear();
        a.scan(&ctx);
        wait(&mut a);
        (ctx, a)
    }

    pub fn wait(a: &mut App) {
        while a.busy() {
            a.receive();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn ffprobe(p: &Path) -> String {
        let out = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "format_tags:stream_tags", "-of", "default=nk=0"]).arg(p).output();
        String::from_utf8_lossy(&out.unwrap().stdout).into_owned()
    }

    #[test]
    fn from_scan_to_library() {
        let (dir, files) = crate::tags::tests::samples("whole");
        let (ctx, mut a) = app_in(&dir);
        assert_eq!(a.rows.len(), files.len());
        let first: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();

        // Template, picture and renaming.
        for (f, v) in [(fields::TITLE, "Stück %#%"), (fields::ARTIST, "Größe"), (fields::ALBUM, "Probe"), (fields::YEAR, "1999"), (fields::TRACK, "%#%")] {
            a.s.template[f] = crate::settings::TemplateLine { value: v.into(), on: true };
        }
        a.s.rename_on = true;
        a.apply_template();
        assert_eq!(a.unsaved(), files.len());
        a.template_pic = Some(cover::prepare(cover::tests::png(300, 300), 100).unwrap());
        a.template_pic_on = true;
        a.apply_template();
        a.s.cover_file = true;
        // Several files: nothing happens before the preview is confirmed.
        a.update(&ctx, What::Both);
        assert!(!a.busy());
        let Some(Dialog::Preview { lines, .. }) = a.dialog.take() else { panic!("no preview") };
        // Five fields, the picture and the name.
        assert_eq!(lines.len(), files.len() * 7);
        assert!(files.iter().zip(&first).all(|(f, b)| std::fs::read(f).unwrap() == *b));
        a.save(&ctx, What::Both);
        wait(&mut a);
        assert!(dir.join(cover::FILE).is_file());
        assert_eq!(a.log, Vec::<String>::new());
        assert_eq!(a.unsaved(), 0);
        for r in &a.rows {
            assert!(matches!(r.result, Some(Ok(_))));
            let name = r.data.path.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.contains(".Stück "), "{name}");
            // A second program must read the same values. It does not know this made-up OFR file,
            // and it reads no tags from raw AAC and TTA the way they are stored here.
            if r.data.path.extension().is_some_and(|e| ["mp3", "flac", "m4a", "ogg", "opus", "spx", "wv"].iter().any(|x| e == *x)) {
                let seen = ffprobe(&r.data.path);
                for want in [r.data.values[fields::TITLE].as_str(), "Größe", "Probe", "1999"] {
                    assert!(seen.contains(want), "{name}: {want} missing in {seen}");
                }
            }
        }
        // Everything back, byte for byte.
        a.undo_last(&ctx);
        wait(&mut a);
        assert_eq!(a.log, Vec::<String>::new());
        assert!(files.iter().zip(&first).all(|(f, b)| std::fs::read(f).unwrap() == *b));
        assert!(!dir.join(cover::FILE).exists());
        assert!(a.undo.is_empty());
        assert!(a.rows.iter().all(|r| r.data.values[fields::TITLE].is_empty()));

        // The same once more, without new names.
        a.s.rename_on = false;
        a.apply_template();
        a.save(&ctx, What::Both);
        wait(&mut a);
        assert_eq!(a.unsaved(), 0);
        assert_eq!(a.undo.len(), 1);

        // Duplicates: all have different names and titles, one copy is added.
        std::fs::copy(dir.join("a.mp3"), dir.join("b.mp3")).unwrap();
        a.find_duplicates(&ctx);
        wait(&mut a);
        let both: Vec<_> = a.dup.groups.iter().find(|g| g.iter().any(|&i| a.dup.files[i].path.ends_with("b.mp3"))).unwrap().clone();
        assert!(both.iter().any(|&i| a.dup.files[i].path.ends_with("a.mp3")));

        // Folders, then back again.
        a.s.restructure.root = dir.join("neu");
        a.s.restructure.levels = vec!["%AR%".into(), "%Y% - %L%".into()];
        a.s.restructure.action = files::Action::Move;
        a.plan(&ctx);
        wait(&mut a);
        assert_eq!(a.plans.len(), files.len() + 1);
        a.confirmed(&ctx, Confirmed::Restructure);
        wait(&mut a);
        assert!(dir.join("neu/Größe/1999 - Probe/a.flac").is_file(), "{:?}", a.log);
        assert!(!dir.join("a.flac").exists());

        // Library with search.
        a.library_import(&ctx, dir.clone());
        wait(&mut a);
        assert_eq!(a.lib.files.len(), files.len() + 1);
        a.libs.search = "größe flac".into();
        a.library_view();
        assert_eq!(a.libs.shown.len(), 1);
        a.undo_last(&ctx);
        assert!(files.iter().all(|f| f.exists()));
        // The step before is still there.
        assert_eq!(a.undo.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn excerpts_carry_the_details() {
        let (dir, _) = crate::tags::tests::samples("clips");
        // This one is only a header without sound.
        std::fs::rename(dir.join("a.ofr"), dir.join("a.nix")).unwrap();
        // A song of 100 s whose pitch tells the place: 200 Hz more every second.
        let song = dir.join("lang.flac");
        let sound = "aevalsrc=0.5*sin(2*PI*(200*t+100*t*t)):s=44100:d=100";
        let made = std::process::Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", sound]).arg(&song).status();
        assert!(made.is_ok_and(|s| s.success()));
        let (ctx, mut a) = app_in(&dir);
        let out = dir.join("karten");
        std::fs::create_dir(&out).unwrap();
        a.s.clips.folder = out.clone();
        a.s.clips.seconds = 20;
        for r in &mut a.rows {
            r.values[fields::TITLE] = "Größe?".into();
            r.values[fields::ARTIST] = "Ä".into();
            r.values[fields::ALBUM] = "Probe (Original Motion Picture Soundtrack)".into();
            r.values[fields::YEAR] = "2004".into();
            assert!(r.genre_missing());
            r.values[fields::GENRE] = "Pop".into();
            assert!(!r.genre_missing());
        }
        a.films_from_albums();
        let long = a.rows.iter().position(|r| r.data.path == song).unwrap();
        a.rows[long].values[fields::ORIGINAL_YEAR] = "1987-03-01".into();
        a.mark_clips(true);
        a.clips.get_mut(&song).unwrap().start = Some(45);
        a.make_clips(&ctx);
        wait(&mut a);
        assert_eq!(a.log, Vec::<String>::new());
        let result = |a: &App| a.clips[&song].result.clone().unwrap().unwrap();
        let first = result(&a);
        let d = tags::read(&first).unwrap();
        assert!((19_900..20_200).contains(&d.audio.ms), "{:?}", d.audio);
        assert_eq!([fields::TITLE, fields::ARTIST, fields::YEAR, fields::FILM].map(|f| d.values[f].as_str()), ["Größe?", "Ä", "1987", "Probe"]);
        assert!(ffprobe(&first).contains("FILM=Probe"), "{}", ffprobe(&first));
        // The song itself is untouched, and nothing but the results is left in the folder.
        assert_eq!(tags::read(&song).unwrap().values[fields::TITLE], "");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), a.rows.len() + 1);

        // Second 10 of the excerpt is second 55 of the song: 200 + 200 * 55 = 11200 Hz.
        let raw = std::process::Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&first).args(["-ss", "10", "-t", "0.02", "-ac", "1", "-f", "s16le", "-"]).output().unwrap().stdout;
        let s: Vec<i16> = raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let crossings = s.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
        let hz = crossings as f64 / 2.0 / (s.len() as f64 / 44100.0);
        assert!((hz - 11_200.0).abs() < 150.0, "{hz}");

        // A second round goes on counting; without names and details nothing gives the song away.
        (a.s.clips.hidden_names, a.s.clips.tags) = (true, false);
        a.mark_clips(false);
        a.clips.get_mut(&song).unwrap().on = true;
        a.make_clips(&ctx);
        wait(&mut a);
        let second = result(&a);
        assert_eq!(second.file_name().unwrap().to_string_lossy(), format!("{:03}.mp3", a.rows.len() + 1));
        let seen = ffprobe(&second);
        assert!(!["Größe", "Probe", "1987"].iter().any(|x| seen.contains(x)), "{seen}");
        let list = crate::lists::read_csv(&std::fs::read_to_string(out.join(clip::LIST)).unwrap(), ';', '"');
        assert_eq!(list.len(), a.rows.len() + 2);
        assert_eq!(list.last().unwrap()[2..], ["Größe?", "Ä", "1987", "Probe", "Pop"]);

        // For the online quiz: named by a mark that stays, no tags, cover next to it.
        let folder = dir.join("quiz");
        std::fs::create_dir(&folder).unwrap();
        a.s.clips = clip::Options { online: true, seconds: 20, folder: folder.clone(), ..Default::default() };
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1500, 1500, image::Rgba([200, 10, 10, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        a.rows[long].pics = Some(PicChange::Swap(Pic { kind: cover::FRONT, mime: "image/png".into(), description: String::new(), data: png.into_inner() }));
        a.make_clips(&ctx);
        wait(&mut a);
        // The song has got its mark; what is not saved yet is still waiting.
        let id = quiz::id_of(&tags::read(&song).unwrap().user).unwrap().unwrap();
        assert_eq!(tags::read(&song).unwrap().values[fields::TITLE], "");
        assert!(a.rows[long].tags_changed() && a.rows[long].values[fields::TITLE] == "Größe?" && a.rows[long].user == a.rows[long].data.user);
        let third = result(&a);
        assert_eq!(third, folder.join(format!("{id}.mp3")));
        let bytes = std::fs::read(&third).unwrap();
        assert!(!bytes.starts_with(b"ID3") && &bytes[bytes.len() - 128..][..3] != b"TAG");
        assert!((19_900..20_200).contains(&tags::read(&third).unwrap().audio.ms));
        let picture = image::open(folder.join(format!("{id}.jpg"))).unwrap();
        assert_eq!((picture.width(), picture.height()), (600, 600));

        // Once more with another title and a fact: the same mark, no second file or line.
        a.rows[long].values[fields::TITLE] = "Anders".into();
        quiz::set_facts(&mut a.rows[long].user, &[quiz::Fact { text: "Sagt \"ja\"; oder".into(), source: "https://x.de".into() }]);
        a.make_clips(&ctx);
        wait(&mut a);
        assert_eq!(result(&a), third);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
        let table = |n: &str| std::fs::read_to_string(folder.join(n)).unwrap();
        assert_eq!(table(quiz::SONGS), format!("id;interpret;titel;jahr;kategorien;quelle;film\r\n\"{id}\";\"Ä\";\"Anders\";\"1987\";\"Pop\";\"lang.flac\";\"Probe\"\r\n"));
        assert_eq!(table(quiz::FACTS), format!("id;info;quelle\r\n\"{id}\";\"Sagt \"\"ja\"\"; oder\";\"https://x.de\"\r\n"));

        // Both times are kept, for the same excerpt at the next export and under another name.
        a.s.clips.start = 7;
        a.s.clips.seconds = 9;
        assert_eq!((a.clip_window(&a.rows[long]), a.own_times()), ((45.0, 20.0), 1));
        let kept = dir.join("zeiten.json");
        clip::save_times(&kept, &a.clips).unwrap();
        let list = clip::load_times(&kept).unwrap();
        let of_song = list.iter().find(|t| t.path == song).unwrap();
        assert_eq!((of_song.id.as_deref(), of_song.start, of_song.seconds), (Some(id.as_str()), Some(45), Some(20)));
        a.clips = [(dir.join("alter name.flac"), clip::Mark { start: Some(45), seconds: Some(20), id: Some(id.clone()), ..Default::default() })].into();
        a.know_clips(0);
        assert_eq!(a.clip_window(&a.rows[long]), (45.0, 20.0));
        a.clips.get_mut(&song).unwrap().on = true;
        a.forget_times();
        assert_eq!((a.clip_window(&a.rows[long]), a.own_times()), ((7.0, 9.0), 0));
        // Another song at the same place does not inherit them.
        let mut m = clip::Mark { start: Some(1), id: Some("a".into()), ..Default::default() };
        m.is_song(None);
        assert!(m.has_times());
        m.is_song(Some("b".into()));
        assert!(!m.has_times());
        std::fs::write(&kept, "kaputt").unwrap();
        assert!(clip::load_times(&kept).is_err() && clip::load_times(&dir.join("fehlt")).unwrap().is_empty());

        // Excerpts for listening do not carry the mark or the facts.
        a.s.clips = clip::Options { seconds: 5, folder: out.clone(), ..Default::default() };
        a.make_clips(&ctx);
        wait(&mut a);
        let heard = tags::read(&result(&a)).unwrap();
        assert!(heard.values[fields::TITLE] == "Anders" && !heard.user.iter().any(|(k, _)| quiz::is_own(k)), "{:?}", heard.user);

        // A copy brings the mark along; neither of the two is made then.
        a.s.clips = clip::Options { online: true, seconds: 5, folder: folder.clone(), ..Default::default() };
        let copy = dir.join("kopie.flac");
        std::fs::copy(&song, &copy).unwrap();
        a.rows.push(Row::new(tags::read(&copy).unwrap()));
        a.clips.entry(copy.clone()).or_default().on = true;
        a.make_clips(&ctx);
        wait(&mut a);
        assert!([&song, &copy].iter().all(|p| a.clips[*p].result.as_ref().unwrap().as_ref().is_err_and(|e| e.contains("doppelt"))));
        a.rows.pop();
        // Without a year nothing is made.
        for f in [fields::YEAR, fields::ORIGINAL_YEAR] {
            a.rows[long].values[f].clear();
        }
        a.make_clips(&ctx);
        wait(&mut a);
        assert!(a.clips[&song].result.clone().unwrap().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_chosen_value_reaches_every_tag() {
        let (dir, _) = crate::tags::tests::samples("picked");
        let (ctx, mut a) = app_in(&dir);
        let p = dir.join("a.mp3");
        let row = |a: &App| a.rows.iter().position(|r| r.data.path == p).unwrap();
        // Two tags that say different things.
        let ws = WriteSettings::default();
        let set = |v: &str| Changes { fields: vec![(fields::ARTIST, v.into()), (fields::TITLE, v.into())], ..Default::default() };
        tags::write(&p, &set("Alt"), &ws).unwrap();
        tags::sync_id3(&p, Sync::NewToOld, false, true, &ws).unwrap();
        let old = std::fs::read(&p).unwrap();
        tags::sync_id3(&p, Sync::OldToNew, false, true, &ws).unwrap();
        tags::write(&p, &set("Neu"), &ws).unwrap();
        let mut both = std::fs::read(&p).unwrap();
        both.extend(&old[old.len() - 128..]);
        std::fs::write(&p, both).unwrap();
        a.scan(&ctx);
        wait(&mut a);

        // The old tag is right about the artist, the new one about the title.
        let i = row(&a);
        a.open_editor(i, 6);
        let e = a.editor.as_mut().unwrap();
        assert_eq!(e.sides.len(), 2);
        assert_eq!(e.compared().into_iter().filter(|k| e.differs(k)).count(), 2);
        e.pick(1, Pick::Field(fields::ARTIST));
        e.pick(0, Pick::Field(fields::TITLE));
        a.keep_editor();
        a.editor = None;
        assert_eq!(a.unsaved(), 1);
        assert_eq!(a.preview_lines(What::Both).len(), 2);
        a.update(&ctx, What::Both);
        wait(&mut a);
        assert_eq!(a.unsaved(), 0);
        for s in tags::sides(&p).unwrap() {
            assert_eq!([&s.values[fields::ARTIST], &s.values[fields::TITLE]], ["Alt", "Neu"], "{}", s.name);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn proposals_reach_the_file_only_with_update() {
        let (dir, _) = crate::tags::tests::samples("checked");
        let (ctx, mut a) = app_in(&dir);
        let path = a.rows[0].data.path.clone();
        (a.rows[0].values[fields::ARTIST], a.rows[0].values[fields::TITLE]) = ("Alt".into(), "Lied".into());
        let finding = crate::check::Finding { known: true, proposals: [Some("Vorschlag".into()), None, Some("1951".into())], ..Default::default() };
        a.rows[0].check = Some(Check { asked: a.rows[0].check_values(), answer: Ok(finding), kept: None });
        (0..3).for_each(|f| a.rows[0].take_proposal(f, 0));
        assert_ne!(tags::read(&path).unwrap().values[fields::ARTIST], "Vorschlag");
        a.save(&ctx, What::Tags);
        wait(&mut a);
        let now = Row::new(tags::read(&path).unwrap());
        assert_eq!((now.values[fields::ARTIST].as_str(), now.year()), ("Vorschlag", "1951"));
        assert_eq!((a.rows[0].check_state(), a.unsaved()), (Some(crate::check::State::Fits), 0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_area_can_be_drawn() {
        use eframe::App as _;
        let (dir, _) = crate::tags::tests::samples("drawn");
        let (ctx, mut a) = app_in(&dir);
        let mut frame = eframe::Frame::_new_kittest();
        let mut draw = |a: &mut App| {
            for _ in 0..3 {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 850.0));
                let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                    a.logic(&ui.ctx().clone(), &mut frame);
                    a.ui(ui, &mut frame);
                });
                out.textures_delta.clear();
            }
        };
        for page in [Page::Edit, Page::Restructure, Page::Duplicates, Page::Library, Page::Clips] {
            a.s.look = if a.s.look == crate::settings::Look::Light { crate::settings::Look::Dark } else { crate::settings::Look::Light };
            a.page = page;
            draw(&mut a);
        }
        a.page = Page::Edit;
        for tab in [RightTab::Template, RightTab::Quick, RightTab::Online] {
            a.right = tab;
            draw(&mut a);
        }
        a.rows[0].values[fields::TITLE] = "neu".into();
        let finding = crate::check::Finding { known: true, proposals: [Some("x".into()), None, Some("1982".into())], others: [vec![], vec![], vec!["1983".into()]], sources: vec![("a".into(), "u".into())] };
        for (i, answer) in [Ok(finding), Err("weg".to_string()), Ok(Default::default())].into_iter().enumerate() {
            a.rows[i].check = Some(Check { asked: a.rows[i].check_values(), answer, kept: None });
        }
        a.trail = vec!["1/3  x".into(), "    y".into()];
        let offers = [offers::Offer::Text("Rock".into()), offers::Offer::Text("Film".into()), offers::Offer::Album(Default::default()), offers::Offer::Cover { link: "https://x".into(), picture: Some(Err("weg".into())) }];
        for (which, offer) in offers.into_iter().enumerate() {
            let [artist, title, _] = a.rows[0].check_values();
            a.rows[0].add_offer(which, offer, [artist, title], ("a".into(), "u".into()));
        }
        for tab in 0..7 {
            a.open_editor(0, tab);
            draw(&mut a);
            assert!(a.editor.is_some());
            a.editor = None;
            a.dialog = Some(Dialog::Options(tab));
            draw(&mut a);
        }
        let convert = ConvertState { preset: 0, folder: None, queue: vec![dir.clone()], log: Vec::new(), edit: true };
        for d in [
            Dialog::Workflow, Dialog::Variables, Dialog::Columns, Dialog::Log, Dialog::About, Dialog::Convert(convert), Dialog::RemoveTags([true; 6]),
            Dialog::Preview { lines: vec![PreviewLine { path: "a".into(), field: "b".into(), old: "c".into(), new: String::new() }], what: What::Both },
            Dialog::Import { head: vec!["Titel".into()], rows: vec![vec!["x".into()]], map: vec![Some(3)] },
            Dialog::Confirm { text: "?".into(), yes: Confirmed::Scan }, Dialog::Properties(0),
            Dialog::Lookup(Box::new(Lookup { path: a.rows[0].data.path.clone(), ..Default::default() })),
            Dialog::Lookup(Box::new(Lookup {
                path: a.rows[0].data.path.clone(),
                words: "x".into(),
                records: Some(Ok(online::Records { list: vec![online::Appearance { title: "A".into(), date: "1982".into(), ..Default::default() }], first: Some(1982), partial: true })),
                article: Some(Ok(Some(online::Article { title: "A".into(), text: "== B ==\nC".into(), url: "u".into() }))),
                facts: vec![quiz::Fact { text: "D".into(), source: "falsch".into() }],
                back: None,
            })),
            Dialog::Claude(None),
            Dialog::Check(CheckView { paths: a.rows.iter().map(|r| r.data.path.clone()).collect(), only_open: true, editing: Some((a.rows[0].data.path.clone(), 1, "x".into())) }),
        ] {
            a.dialog = Some(d);
            draw(&mut a);
            assert!(a.dialog.is_some());
            a.dialog = None;
        }
        for n in 0..6 {
            a.s.columns = Column::preset(n);
            draw(&mut a);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
