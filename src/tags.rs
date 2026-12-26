//! One view of the metadata of every supported format.
//!
//! `read` collects the values of all tags in a file into one list ordered like
//! `fields::FIELDS`; `write` changes only the fields it is told to change.

use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::AudioFile;
use lofty::flac::FlacFile;
use lofty::id3::v1::GENRES;
use lofty::mp4::{Atom, AtomData, AtomIdent, DataType, Ilst, Mp4File};
use lofty::ogg::tag::VorbisComments;
use lofty::ogg::{OggPictureStorage, OpusFile, SpeexFile, VorbisFile};
use lofty::picture::{MimeType, Picture, PictureType};
use serde::{Deserialize, Serialize};

use crate::fields::{self, Id3, Mp4, FIELDS};
use crate::i18n::tr;
use crate::id3v2;
pub use crate::id3v2::Pic;
use crate::tail::{self, ApeItem, Id3v1, Tail};
use crate::undo::Undo;

pub type Result<T> = std::result::Result<T, String>;

/// Text placed between several values of one field.
const JOIN: &str = "; ";
const ITUNES: &str = "com.apple.iTunes";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub enum Kind {
    Mpeg,
    Aac,
    Flac,
    Ape,
    Mpc,
    WavPack,
    OptimFrog,
    TrueAudio,
    Vorbis,
    Opus,
    Speex,
    Mp4,
}

#[derive(Clone, Copy, PartialEq)]
enum Family {
    Id3,
    Ape,
    Vorbis,
    Mp4,
}

/// File type choices with their masks, in the order of the list on screen.
pub const TYPES: &[(&str, &[&str])] = &[
    ("MP3 (MPEG Layer 3)", &["mp3"]),
    ("AAC", &["aac"]),
    ("Ogg Vorbis", &["ogg", "oga"]),
    ("Musepack", &["mpc", "mp+", "mpp"]),
    ("Monkey's Audio", &["ape"]),
    ("FLAC", &["flac", "fla"]),
    ("WavPack", &["wv"]),
    ("MP4 / M4A", &["mp4", "m4a", "m4b"]),
    ("OptimFROG", &["ofr", "ofs"]),
    ("Speex", &["spx"]),
    ("True Audio", &["tta"]),
    ("Opus", &["opus"]),
];

pub fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn is_audio(path: &Path) -> bool {
    let ext = extension(path);
    TYPES.iter().any(|(_, list)| list.contains(&ext.as_str()))
}

impl Kind {
    pub fn of(path: &Path) -> Option<Kind> {
        Some(match extension(path).as_str() {
            "mp3" => Kind::Mpeg,
            "aac" => Kind::Aac,
            "flac" | "fla" => Kind::Flac,
            "ape" => Kind::Ape,
            "mpc" | "mp+" | "mpp" => Kind::Mpc,
            "wv" => Kind::WavPack,
            "ofr" | "ofs" => Kind::OptimFrog,
            "tta" => Kind::TrueAudio,
            "spx" => Kind::Speex,
            "opus" => Kind::Opus,
            "mp4" | "m4a" | "m4b" => Kind::Mp4,
            "ogg" | "oga" => {
                // The ending does not say which of the Ogg formats is inside.
                let mut head = Vec::new();
                File::open(path).ok()?.take(64).read_to_end(&mut head).ok()?;
                match head.get(28..) {
                    Some(b) if b.starts_with(b"OpusHead") => Kind::Opus,
                    Some(b) if b.starts_with(b"Speex") => Kind::Speex,
                    _ => Kind::Vorbis,
                }
            }
            _ => return None,
        })
    }

    /// MP3 and AAC.
    pub fn is_id3(self) -> bool {
        self.family() == Family::Id3
    }

    fn family(self) -> Family {
        match self {
            Kind::Mpeg | Kind::Aac => Family::Id3,
            Kind::Ape | Kind::Mpc | Kind::WavPack | Kind::OptimFrog | Kind::TrueAudio => Family::Ape,
            Kind::Flac | Kind::Vorbis | Kind::Opus | Kind::Speex => Family::Vorbis,
            Kind::Mp4 => Family::Mp4,
        }
    }

    /// Whether this file type can hold the tag, in the order of `TAG_NAMES`.
    pub fn can_hold(self, tag: usize) -> bool {
        match self.family() {
            Family::Id3 | Family::Ape => matches!(tag, 0 | 1 | 2 | 4),
            Family::Vorbis => tag == 3 || (self == Kind::Flac && tag == 2),
            Family::Mp4 => tag == 5,
        }
    }
}

pub const TAG_NAMES: [&str; 6] = ["ID3v1", "Lyrics3", "ID3v2", "Vorbis", "APEv2", "MP4"];
const V1: usize = 0;
const LYR: usize = 1;
const V2: usize = 2;
const VORBIS: usize = 3;
const APE: usize = 4;
const MP4: usize = 5;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Audio {
    /// kbit/s
    pub bitrate: u32,
    pub vbr: bool,
    pub samplerate: u32,
    pub mode: String,
    pub encoder: String,
    pub ms: u64,
}

#[derive(Clone, Debug)]
pub struct FileData {
    pub path: PathBuf,
    pub kind: Kind,
    pub values: Vec<String>,
    pub user: Vec<(String, String)>,
    pub pictures: usize,
    /// Which tags are in the file, in the order of `TAG_NAMES`.
    pub tags: [bool; 6],
    pub audio: Audio,
    pub size: u64,
    pub tag_size: u64,
    pub modified: SystemTime,
}

/// Version of the ID3v2 tag in MP3 and AAC files.
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum Id3Version {
    /// 2.3 with UTF-16; every player reads it.
    #[default]
    V23,
    /// 2.4 with UTF-8.
    V24,
}

impl Id3Version {
    fn major(self) -> u8 {
        match self {
            Id3Version::V23 => 3,
            Id3Version::V24 => 4,
        }
    }
}

#[derive(Clone, Debug)]
pub struct WriteSettings {
    pub version: Id3Version,
    /// Removes ID3v1 and APEv2 from MP3 and AAC files; otherwise existing ones are kept in step.
    pub remove_old: bool,
    pub padding: usize,
    pub keep_date: bool,
    /// Where the old state of changed files is kept.
    pub undo: Option<Arc<Undo>>,
}

impl Default for WriteSettings {
    fn default() -> Self {
        WriteSettings { version: Id3Version::V23, remove_old: false, padding: 256, keep_date: false, undo: None }
    }
}

#[derive(Default)]
pub struct Changes {
    /// Field number and new value; an empty value removes the field.
    pub fields: Vec<(usize, String)>,
    pub user: Vec<(String, String)>,
    /// `Some` replaces all pictures of the file.
    pub pictures: Option<Vec<Pic>>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.user.is_empty() && self.pictures.is_none()
    }
}

fn say<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn unknown_type() -> String {
    tr("Dieser Dateityp wird nicht unterstützt.", "This file type is not supported.").to_string()
}

/// Values gathered from one tag before they are merged.
struct Gathered {
    values: Vec<String>,
    user: Vec<(String, String)>,
}

impl Gathered {
    fn new() -> Self {
        Gathered { values: vec![String::new(); fields::count()], user: Vec::new() }
    }

    /// Adds a value stored under a name; a second value of the same name is joined.
    fn add_named(&mut self, key: &str, value: &str) {
        if value.is_empty() {
            return;
        }
        let slot = match fields::by_key(key) {
            Some(i) => &mut self.values[i],
            None => match self.user.iter().position(|(k, _)| k.eq_ignore_ascii_case(key)) {
                Some(n) => &mut self.user[n].1,
                None => {
                    self.user.push((key.to_string(), value.to_string()));
                    return;
                }
            },
        };
        if slot.is_empty() {
            *slot = value.to_string();
        } else if !slot.split(JOIN).any(|v| v == value) {
            slot.push_str(JOIN);
            slot.push_str(value);
        }
    }

    /// Fills gaps from a less important tag.
    fn fill_from(&mut self, other: Gathered) {
        for (a, b) in self.values.iter_mut().zip(other.values) {
            if a.is_empty() {
                *a = b;
            }
        }
        for (k, v) in other.user {
            if !self.user.iter().any(|(o, _)| o.eq_ignore_ascii_case(&k)) {
                self.user.push((k, v));
            }
        }
    }
}

/// Turns "(17)", "17" and "(17)Rock" into a genre name.
fn genre_name(raw: &str) -> String {
    let by_number = |s: &str| s.parse::<usize>().ok().and_then(|n| GENRES.get(n)).map(|g| g.to_string());
    if let Some(name) = by_number(raw) {
        return name;
    }
    if let Some((number, rest)) = raw.strip_prefix('(').and_then(|r| r.split_once(')')) {
        if let Some(name) = by_number(number) {
            return if rest.is_empty() { name } else { rest.to_string() };
        }
    }
    raw.to_string()
}

fn from_id3v2(tag: &id3v2::Tag) -> Gathered {
    let mut g = Gathered::new();
    let pick = |list: Vec<(String, String)>, skip_itunes: bool| {
        let mut list: Vec<_> = list.into_iter().filter(|(d, _)| !(skip_itunes && d.starts_with("iTun"))).collect();
        list.sort_by_key(|(d, _)| !d.is_empty());
        list.into_iter().next().map(|(_, v)| v)
    };
    for (i, f) in FIELDS.iter().enumerate() {
        let value = match f.id3 {
            Id3::Text("TYER") => tag.text("TDRC").or_else(|| tag.text("TYER")),
            Id3::Text("TORY") => tag.text("TDOR").or_else(|| tag.text("TORY")),
            Id3::Text("TCON") => tag.text("TCON").map(|t| genre_name(&t)),
            Id3::Text(id) => tag.text(id),
            Id3::Url(id) => tag.url(id),
            Id3::UserUrl => pick(tag.user("WXXX"), false),
            Id3::Comment => pick(tag.language_texts("COMM"), true),
            Id3::Lyrics => pick(tag.language_texts("USLT"), false),
            Id3::People => Some(people_to_text(&tag.people())),
            Id3::UserText(_) => None,
        };
        g.values[i] = value.unwrap_or_default();
    }
    for (name, value) in tag.user("TXXX") {
        // A standard field that this tag keeps in its own frame wins over a TXXX copy.
        match fields::by_key(&name) {
            Some(i) if !g.values[i].is_empty() && !matches!(FIELDS[i].id3, Id3::UserText(_)) => {}
            _ => g.add_named(&name, &value),
        }
    }
    g
}

pub fn people_to_text(people: &[(String, String)]) -> String {
    people.iter().map(|(role, name)| format!("{role}: {name}")).collect::<Vec<_>>().join(JOIN)
}

pub fn text_to_people(text: &str) -> Vec<(String, String)> {
    text.split([';', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once(':') {
            Some((role, name)) => (role.trim().to_string(), name.trim().to_string()),
            None => (String::new(), p.to_string()),
        })
        .collect()
}

fn from_id3v1(t: &Id3v1) -> Gathered {
    let mut g = Gathered::new();
    g.values[fields::TITLE] = t.title.clone();
    g.values[fields::ARTIST] = t.artist.clone();
    g.values[fields::ALBUM] = t.album.clone();
    g.values[fields::YEAR] = t.year.clone();
    g.values[fields::COMMENT] = t.comment.clone();
    if t.track > 0 {
        g.values[fields::TRACK] = t.track.to_string();
    }
    g.values[fields::GENRE] = GENRES.get(t.genre as usize).map(|s| s.to_string()).unwrap_or_default();
    g
}

fn from_ape(items: &[ApeItem]) -> Gathered {
    let mut g = Gathered::new();
    for i in items.iter().filter(|i| !i.is_binary()) {
        g.add_named(&i.key, &i.text());
    }
    g
}

fn from_vorbis(c: &VorbisComments) -> Gathered {
    let mut g = Gathered::new();
    for (k, v) in c.items() {
        if !k.eq_ignore_ascii_case("METADATA_BLOCK_PICTURE") {
            g.add_named(k, v);
        }
    }
    g
}

fn atom_text(d: &AtomData) -> Option<String> {
    match d {
        AtomData::UTF8(s) | AtomData::UTF16(s) => Some(s.clone()),
        AtomData::SignedInteger(n) => Some(n.to_string()),
        AtomData::UnsignedInteger(n) => Some(n.to_string()),
        AtomData::Bool(b) => Some(u8::from(*b).to_string()),
        _ => None,
    }
}

fn atom_pair(d: &AtomData) -> Option<String> {
    let AtomData::Unknown { data, .. } = d else { return atom_text(d) };
    let n = |i: usize| data.get(i..i + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
    match (n(2), n(4)) {
        (0, 0) => None,
        (a, 0) => Some(a.to_string()),
        (a, b) => Some(format!("{a}/{b}")),
    }
}

fn from_mp4(tag: &Ilst) -> Gathered {
    let mut g = Gathered::new();
    let first = |id: &[u8; 4]| tag.get(&AtomIdent::Fourcc(*id)).and_then(|a| a.data().next());
    for (i, f) in FIELDS.iter().enumerate() {
        let value = match f.mp4 {
            Mp4::Text(id) => {
                let all = |id: [u8; 4]| {
                    tag.get(&AtomIdent::Fourcc(id)).map(|a| a.data().filter_map(atom_text).collect::<Vec<_>>().join(JOIN))
                };
                all(id).or_else(|| if &id == b"cprt" { all(*b"\xa9cpy") } else { None })
            }
            Mp4::Pair(id) => first(&id).and_then(atom_pair),
            Mp4::Genre => first(b"\xa9gen").and_then(atom_text).or_else(|| match first(b"gnre")? {
                AtomData::Unknown { data, .. } => {
                    let n = data.iter().fold(0usize, |n, &b| (n << 8 | b as usize) & 0xffff);
                    GENRES.get(n.checked_sub(1)?).map(|s| s.to_string())
                }
                _ => None,
            }),
            Mp4::Tempo => first(b"tmpo").and_then(|d| match d {
                AtomData::Unknown { data, .. } => Some(data.iter().fold(0u32, |n, &b| n << 8 | b as u32).to_string()),
                d => atom_text(d),
            }).filter(|s| s != "0"),
            Mp4::Flag(id) => first(&id).and_then(|d| match d {
                AtomData::Unknown { data, .. } => Some(u8::from(data.iter().any(|&b| b != 0)).to_string()),
                d => atom_text(d),
            }).filter(|s| s != "0"),
            Mp4::Free => None,
        };
        g.values[i] = value.unwrap_or_default();
    }
    for atom in tag {
        if let AtomIdent::Freeform { mean, name } = atom.ident() {
            if mean == ITUNES && !name.starts_with("iTun") {
                for v in atom.data().filter_map(atom_text) {
                    g.add_named(name, &v);
                }
            }
        }
    }
    g
}

fn from_picture(p: &Picture) -> Pic {
    Pic {
        kind: p.pic_type().as_u8(),
        mime: p.mime_type().map(|m| m.as_str().to_string()).unwrap_or_else(|| sniff_mime(p.data()).to_string()),
        description: p.description().unwrap_or_default().to_string(),
        data: p.data().to_vec(),
    }
}

fn to_picture(p: &Pic) -> Picture {
    Picture::unchecked(p.data.clone())
        .pic_type(PictureType::from_u8(p.kind))
        .mime_type(MimeType::from_str(&p.mime))
        .description(p.description.clone())
        .build()
}

pub fn sniff_mime(data: &[u8]) -> &'static str {
    match data {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'G', b'I', b'F', ..] => "image/gif",
        [b'B', b'M', ..] => "image/bmp",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => "image/jpeg",
    }
}

/// The names of the 21 picture types shared by all formats.
pub fn picture_types() -> [&'static str; 21] {
    [
        tr("Andere", "Other"), tr("Symbol 32×32", "Icon 32×32"), tr("Anderes Symbol", "Other icon"),
        tr("Vorderseite", "Cover (front)"), tr("Rückseite", "Cover (back)"), tr("Beiheft", "Leaflet page"),
        tr("Tonträger", "Media"), tr("Hauptkünstler", "Lead artist"), tr("Künstler", "Artist"),
        tr("Dirigent", "Conductor"), tr("Band/Orchester", "Band/orchestra"), tr("Komponist", "Composer"),
        tr("Textdichter", "Lyricist"), tr("Aufnahmeort", "Recording location"), tr("Während der Aufnahme", "During recording"),
        tr("Während des Auftritts", "During performance"), tr("Videobild", "Video capture"), tr("Bunter Fisch", "A bright coloured fish"),
        tr("Illustration", "Illustration"), tr("Bandlogo", "Band logo"), tr("Verlagslogo", "Publisher logo"),
    ]
}

// ---------------------------------------------------------------- opening

enum Ogg {
    Vorbis(VorbisFile),
    Opus(OpusFile),
    Speex(SpeexFile),
    Flac(FlacFile),
}

fn parse_options() -> ParseOptions {
    // Without this, "3/12" would be split into two separate entries.
    ParseOptions::new().implicit_conversions(false)
}

impl Ogg {
    fn open(path: &Path, kind: Kind) -> Result<Ogg> {
        let mut f = File::open(path).map_err(say)?;
        let o = parse_options();
        Ok(match kind {
            Kind::Opus => Ogg::Opus(OpusFile::read_from(&mut f, o).map_err(say)?),
            Kind::Speex => Ogg::Speex(SpeexFile::read_from(&mut f, o).map_err(say)?),
            Kind::Flac => Ogg::Flac(FlacFile::read_from(&mut f, o).map_err(say)?),
            _ => Ogg::Vorbis(VorbisFile::read_from(&mut f, o).map_err(say)?),
        })
    }

    fn comments(&self) -> Option<&VorbisComments> {
        match self {
            Ogg::Vorbis(f) => Some(f.vorbis_comments()),
            Ogg::Opus(f) => Some(f.vorbis_comments()),
            Ogg::Speex(f) => Some(f.vorbis_comments()),
            Ogg::Flac(f) => f.vorbis_comments(),
        }
    }

    fn comments_mut(&mut self) -> &mut VorbisComments {
        match self {
            Ogg::Vorbis(f) => f.vorbis_comments_mut(),
            Ogg::Opus(f) => f.vorbis_comments_mut(),
            Ogg::Speex(f) => f.vorbis_comments_mut(),
            Ogg::Flac(f) => {
                if f.vorbis_comments().is_none() {
                    f.set_vorbis_comments(VorbisComments::new());
                }
                f.vorbis_comments_mut().expect("just set")
            }
        }
    }

    fn pictures(&self) -> Vec<&Picture> {
        let mut out: Vec<&Picture> = Vec::new();
        if let Ogg::Flac(f) = self {
            out.extend(f.pictures().iter().map(|(p, _)| p));
        }
        out.extend(self.comments().into_iter().flat_map(|c| c.pictures().iter().map(|(p, _)| p)));
        out
    }

    fn set_pictures(&mut self, list: &[Pic]) -> Result<()> {
        self.comments_mut().remove_pictures();
        if let Ogg::Flac(f) = self {
            f.remove_pictures();
            for p in list {
                let picture = to_picture(p);
                let info = lofty::picture::PictureInformation::from_picture(&picture).unwrap_or_default();
                f.insert_picture(picture, Some(info)).map_err(say)?;
            }
            return Ok(());
        }
        for p in list {
            let picture = to_picture(p);
            let info = lofty::picture::PictureInformation::from_picture(&picture).unwrap_or_default();
            self.comments_mut().insert_picture(picture, Some(info)).map_err(say)?;
        }
        Ok(())
    }

    fn save(&self, path: &Path) -> Result<()> {
        let o = WriteOptions::new();
        match self {
            Ogg::Vorbis(f) => f.save_to_path(path, o),
            Ogg::Opus(f) => f.save_to_path(path, o),
            Ogg::Speex(f) => f.save_to_path(path, o),
            Ogg::Flac(f) => f.save_to_path(path, o),
        }
        .map_err(say)
    }
}

fn open_mp4(path: &Path) -> Result<Mp4File> {
    Mp4File::read_from(&mut File::open(path).map_err(say)?, parse_options()).map_err(say)
}

fn ape_pictures(items: &[ApeItem]) -> Vec<Pic> {
    items
        .iter()
        .filter(|i| is_ape_cover(i))
        .map(|i| {
            let cut = i.value.iter().position(|&b| b == 0).map_or(0, |p| p + 1);
            let data = i.value[cut..].to_vec();
            Pic {
                kind: PictureType::from_ape_key(&i.key).as_u8(),
                mime: sniff_mime(&data).to_string(),
                description: String::from_utf8_lossy(&i.value[..cut.saturating_sub(1)]).into_owned(),
                data,
            }
        })
        .collect()
}

// ---------------------------------------------------------------- reading

/// The content of one of several tags in the same file.
pub struct Side {
    pub name: String,
    pub values: Vec<String>,
    pub user: Vec<(String, String)>,
    is_id3v1: bool,
}

impl Side {
    /// Whether this tag says the same, as far as it has room for it. An empty place is no contradiction.
    pub fn agrees(&self, field: usize, value: &str) -> bool {
        let own = &self.values[field];
        if own.is_empty() || own == value {
            return true;
        }
        if self.is_id3v1 {
            let mut t = Id3v1::default();
            set_id3v1(&mut t, field, value);
            return from_id3v1(&t.stored()).values[field] == *own;
        }
        // One tag may know the day, the other only the year.
        let year = |v: &str| v.len() == 4 && id3v2::year_of(v) == Some(v);
        matches!(field, fields::YEAR | fields::ORIGINAL_YEAR) && (year(own) || year(value)) && id3v2::year_of(own) == id3v2::year_of(value)
    }

    pub fn user_value(&self, key: &str) -> &str {
        self.user.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map_or("", |(_, v)| v)
    }
}

/// All tags of a file, the one that counts first. Empty for formats with only one kind of tag.
pub fn sides(path: &Path) -> Result<Vec<Side>> {
    let kind = Kind::of(path).ok_or_else(unknown_type)?;
    if !matches!(kind.family(), Family::Id3 | Family::Ape) {
        return Ok(Vec::new());
    }
    let mut file = File::open(path).map_err(say)?;
    let v2 = id3v2::read(&mut file).map_err(say)?;
    let tail = tail::read(&mut file).map_err(say)?;
    let side = |name: String, g: Gathered, is_id3v1| Side { name, values: g.values, user: g.user, is_id3v1 };
    let mut list = Vec::new();
    if let Some(t) = &v2 {
        list.push(side(format!("ID3v2.{}", t.major), from_id3v2(t), false));
    }
    if let Some(t) = &tail.ape {
        let at = if kind.family() == Family::Ape { 0 } else { list.len() };
        list.insert(at, side("APEv2".into(), from_ape(t), false));
    }
    if let Some(t) = &tail.id3v1 {
        list.push(side("ID3v1".into(), from_id3v1(t), true));
    }
    if let Some(text) = tail.lyrics3_text() {
        let mut g = Gathered::new();
        g.values[fields::LYRICS] = text;
        list.push(side("Lyrics3".into(), g, false));
    }
    Ok(list)
}

pub fn read(path: &Path) -> Result<FileData> {
    let kind = Kind::of(path).ok_or_else(unknown_type)?;
    let mut file = File::open(path).map_err(say)?;
    let meta = file.metadata().map_err(say)?;
    let size = meta.len();
    let mut tags = [false; 6];
    let mut tag_size = 0;
    let (gathered, pictures);
    match kind.family() {
        Family::Id3 | Family::Ape => {
            let v2 = id3v2::read(&mut file).map_err(say)?;
            let tail = tail::read(&mut file).map_err(say)?;
            tags[V1] = tail.id3v1.is_some();
            tags[LYR] = tail.lyrics3.is_some();
            tags[V2] = v2.is_some();
            tags[APE] = tail.ape.is_some();
            tag_size = v2.as_ref().map_or(0, |t| t.total) + (size - tail.start);
            let mut parts = vec![v2.as_ref().map(from_id3v2), tail.ape.as_deref().map(from_ape)];
            if kind.family() == Family::Ape {
                parts.reverse();
            }
            parts.push(tail.id3v1.as_ref().map(from_id3v1));
            let mut g = Gathered::new();
            for p in parts.into_iter().flatten() {
                g.fill_from(p);
            }
            if g.values[fields::LYRICS].is_empty() {
                g.values[fields::LYRICS] = tail.lyrics3_text().unwrap_or_default();
            }
            let ape = tail.ape.as_deref().map_or(0, |i| ape_pictures(i).len());
            pictures = match v2.map_or(0, |t| t.picture_count()) {
                0 => ape,
                n if ape == 0 || kind.family() == Family::Id3 => n,
                _ => ape,
            };
            gathered = g;
        }
        Family::Vorbis => {
            let f = Ogg::open(path, kind)?;
            tags[VORBIS] = f.comments().is_some_and(|c| c.items().len() > 0) || !f.pictures().is_empty();
            tags[V2] = kind == Kind::Flac && id3v2::size_at_start(&mut file).map_err(say)? > 0;
            pictures = f.pictures().len();
            gathered = f.comments().map(from_vorbis).unwrap_or_else(Gathered::new);
            if let Some(c) = f.comments() {
                tag_size = c.items().map(|(k, v)| (k.len() + v.len() + 5) as u64).sum::<u64>()
                    + f.pictures().iter().map(|p| p.data().len() as u64).sum::<u64>();
            }
        }
        Family::Mp4 => {
            let f = open_mp4(path)?;
            let tag = f.ilst();
            tags[MP4] = tag.is_some_and(|t| t.into_iter().next().is_some());
            pictures = tag.and_then(|t| t.pictures()).map_or(0, |p| p.count());
            gathered = tag.map(from_mp4).unwrap_or_else(Gathered::new);
            if let Some(t) = tag {
                tag_size = gathered.values.iter().chain(gathered.user.iter().map(|(_, v)| v)).filter(|v| !v.is_empty()).map(|v| v.len() as u64 + 24).sum::<u64>()
                    + t.pictures().map_or(0, |p| p.map(|p| p.data().len() as u64).sum());
            }
        }
    }
    // A file whose sound cannot be measured can still be tagged.
    let audio = crate::audio::inspect(path, kind).unwrap_or_default();
    Ok(FileData {
        path: path.to_path_buf(),
        kind,
        values: gathered.values,
        user: gathered.user,
        pictures,
        tags,
        audio,
        size,
        tag_size,
        modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
    })
}

pub fn read_pictures(path: &Path) -> Result<Vec<Pic>> {
    let kind = Kind::of(path).ok_or_else(unknown_type)?;
    Ok(match kind.family() {
        Family::Id3 | Family::Ape => {
            let mut file = File::open(path).map_err(say)?;
            let v2 = id3v2::read(&mut file).map_err(say)?.map(|t| t.pictures()).unwrap_or_default();
            let ape = tail::read(&mut file).map_err(say)?.ape.as_deref().map(ape_pictures).unwrap_or_default();
            if v2.is_empty() || (kind.family() == Family::Ape && !ape.is_empty()) { ape } else { v2 }
        }
        Family::Vorbis => Ogg::open(path, kind)?.pictures().into_iter().map(from_picture).collect(),
        Family::Mp4 => {
            let mut list: Vec<Pic> = open_mp4(path)?.ilst().and_then(|t| t.pictures().map(|p| p.map(from_picture).collect())).unwrap_or_default();
            // The format does not name the kinds; the first picture is the cover.
            if let Some(p) = list.first_mut() {
                p.kind = crate::cover::FRONT;
            }
            list
        }
    })
}

// ---------------------------------------------------------------- writing

fn language(values: &[String]) -> String {
    values[fields::LANGUAGE].to_lowercase()
}

fn set_id3v2(tag: &mut id3v2::Tag, field: usize, value: &str, lang: &str) {
    match FIELDS[field].id3 {
        Id3::Text("TYER") => tag.set_date(value),
        Id3::Text("TORY") => tag.set_original_date(value),
        Id3::Text(id) => tag.set_text(id, value),
        Id3::UserText(name) => {
            for also in FIELDS[field].also {
                tag.set_user("TXXX", also, "");
            }
            tag.set_user("TXXX", name, value);
        }
        Id3::Url(id) => tag.set_url(id, value),
        Id3::UserUrl => tag.set_user("WXXX", "", value),
        Id3::Comment => tag.set_language_text("COMM", lang, "", value),
        Id3::Lyrics => {
            tag.remove("USLT");
            tag.set_language_text("USLT", lang, "", value);
        }
        Id3::People => tag.set_people(&text_to_people(value)),
    }
    if value.is_empty() {
        // Copies under a free name would make the removed value come back.
        for name in [FIELDS[field].vorbis].iter().chain(FIELDS[field].also) {
            tag.set_user("TXXX", name, "");
        }
        if matches!(FIELDS[field].id3, Id3::Comment) {
            let shown: Vec<String> = tag.language_texts("COMM").into_iter().map(|(d, _)| d).filter(|d| !d.starts_with("iTun")).collect();
            for d in shown {
                tag.set_language_text("COMM", lang, &d, "");
            }
        }
        if matches!(FIELDS[field].id3, Id3::UserUrl) {
            tag.remove("WXXX");
        }
    }
}

/// Fields ID3v1 has a place for.
const BASIC: [usize; 7] = [fields::TITLE, fields::ARTIST, fields::ALBUM, fields::YEAR, fields::COMMENT, fields::TRACK, fields::GENRE];

/// Whether ID3v1 can show this value, apart from its length.
fn fits_id3v1(field: usize, value: &str) -> bool {
    if field == fields::GENRE {
        GENRES.iter().any(|g| g.eq_ignore_ascii_case(value))
    } else {
        value.chars().all(|c| (c as u32) < 256)
    }
}

fn set_id3v1(t: &mut Id3v1, field: usize, value: &str) {
    match field {
        fields::TITLE => t.title = value.to_string(),
        fields::ARTIST => t.artist = value.to_string(),
        fields::ALBUM => t.album = value.to_string(),
        fields::YEAR => t.year = value.chars().take(4).collect(),
        fields::COMMENT => t.comment = value.lines().next().unwrap_or("").to_string(),
        fields::TRACK => t.track = value.split('/').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0),
        fields::GENRE => {
            t.genre = if value.is_empty() {
                255
            } else {
                // Names outside the fixed list are stored as "Other", which is number 12.
                GENRES.iter().position(|g| g.eq_ignore_ascii_case(value)).unwrap_or(12) as u8
            }
        }
        _ => {}
    }
}

fn set_ape(tail: &mut Tail, field: usize, value: &str) {
    for name in FIELDS[field].also.iter().chain([&FIELDS[field].vorbis]) {
        tail.set_ape(name, "");
    }
    tail.set_ape(FIELDS[field].ape, value);
}

fn is_ape_cover(i: &ApeItem) -> bool {
    i.is_binary() && i.key.to_lowercase().starts_with("cover art")
}

fn set_ape_pictures(items: &mut Vec<ApeItem>, list: &[Pic]) {
    items.retain(|i| !is_ape_cover(i));
    for p in list {
        let key = PictureType::from_u8(p.kind).as_ape_key().unwrap_or("Cover Art (Other)").to_string();
        // The format allows every key only once.
        if items.iter().any(|i| i.key.eq_ignore_ascii_case(&key)) {
            continue;
        }
        let mut value = p.description.as_bytes().to_vec();
        value.push(0);
        value.extend_from_slice(&p.data);
        items.push(ApeItem { key, flags: 2, value });
    }
}

fn set_vorbis(c: &mut VorbisComments, key: &str, also: &[&str], value: &str) {
    let several = c.get_all(key).count() > 1;
    for name in also.iter().chain([&key]) {
        c.remove(name).for_each(drop);
    }
    if several {
        value.split(JOIN).filter(|v| !v.is_empty()).for_each(|v| c.push(key.to_string(), v.to_string()));
    } else if !value.is_empty() {
        c.push(key.to_string(), value.to_string());
    }
}

fn set_mp4_free(tag: &mut Ilst, name: &str, value: &str) {
    tag.retain(|a| !matches!(a.ident(), AtomIdent::Freeform { mean, name: n } if mean == ITUNES && n.eq_ignore_ascii_case(name)));
    if !value.is_empty() {
        let ident = AtomIdent::Freeform { mean: Cow::Borrowed(ITUNES), name: Cow::Owned(name.to_string()) };
        tag.replace_atom(Atom::new(ident, AtomData::UTF8(value.to_string())));
    }
}

fn set_mp4(tag: &mut Ilst, field: usize, value: &str) {
    let mut put = |id: [u8; 4], data: Option<AtomData>| {
        tag.retain(|a| a.ident() != &AtomIdent::Fourcc(id));
        if let Some(d) = data {
            tag.replace_atom(Atom::new(AtomIdent::Fourcc(id), d));
        }
    };
    match FIELDS[field].mp4 {
        Mp4::Text(id) => {
            if &id == b"cprt" {
                put(*b"\xa9cpy", None);
            }
            put(id, (!value.is_empty()).then(|| AtomData::UTF8(value.to_string())));
        }
        Mp4::Pair(id) => {
            let mut parts = value.split('/').map(|n| n.trim().parse::<u16>().unwrap_or(0));
            let (a, b) = (parts.next().unwrap_or(0).to_be_bytes(), parts.next().unwrap_or(0).to_be_bytes());
            let mut data = vec![0, 0, a[0], a[1], b[0], b[1]];
            if &id == b"trkn" {
                data.extend([0, 0]);
            }
            let any = data.iter().any(|&b| b != 0);
            put(id, any.then_some(AtomData::Unknown { code: DataType::Reserved, data }));
        }
        Mp4::Genre => {
            put(*b"gnre", None);
            put(*b"\xa9gen", (!value.is_empty()).then(|| AtomData::UTF8(value.to_string())));
        }
        Mp4::Tempo => {
            let bpm = value.trim().split(['.', ',']).next().and_then(|n| n.parse::<u16>().ok());
            put(*b"tmpo", bpm.map(|n| AtomData::Unknown { code: DataType::BeSignedInteger, data: n.to_be_bytes().to_vec() }));
        }
        Mp4::Flag(id) => {
            let on = !matches!(value.trim(), "" | "0");
            put(id, on.then_some(AtomData::Bool(true)));
        }
        Mp4::Free => {}
    }
    for name in FIELDS[field].also {
        set_mp4_free(tag, name, "");
    }
    let free = FIELDS[field].mp4 == Mp4::Free;
    set_mp4_free(tag, FIELDS[field].vorbis, if free { value } else { "" });
}

/// A second file next to the original. It takes the original's place only when
/// it is complete, so an interruption cannot damage the music.
struct Replacement {
    original: PathBuf,
    temp: PathBuf,
}

impl Replacement {
    fn new(path: &Path) -> Result<Self> {
        let original = path.canonicalize().map_err(say)?;
        let temp = crate::undo::temp_name(&original);
        Ok(Replacement { original, temp })
    }

    fn finish(self) -> Result<()> {
        let rights = std::fs::metadata(&self.original).map_err(say)?.permissions();
        std::fs::set_permissions(&self.temp, rights).map_err(say)?;
        std::fs::rename(&self.temp, &self.original).map_err(say)
    }
}

impl Drop for Replacement {
    fn drop(&mut self) {
        // Gone already after `finish`; otherwise this clears a half-written copy.
        let _ = std::fs::remove_file(&self.temp);
    }
}

/// What a finished file is compared with: its old state and the changes that were asked for.
type Expect<'a> = Option<(&'a FileData, &'a Changes)>;

/// Writes a second file, checks it, and only then puts it in the place of the original.
/// `make` gets the original and the path of the new file.
fn replace(path: &Path, settings: &WriteSettings, expect: Expect, make: impl FnOnce(&Path, &Path) -> Result<()>) -> Result<()> {
    let r = Replacement::new(path)?;
    make(&r.original, &r.temp)?;
    // Windows allows this only for files opened for writing.
    File::options().write(true).open(&r.temp).and_then(|f| f.sync_all()).map_err(say)?;
    check(&r, expect).map_err(|e| format!("{}: {e}", tr("Nicht gespeichert, die Datei ist unverändert", "Not saved, the file is unchanged")))?;
    let Some(undo) = &settings.undo else { return r.finish() };
    undo.record(&r.original, &r.temp)?;
    let original = r.original.clone();
    r.finish().inspect_err(|_| undo.forget(&original))
}

fn check(r: &Replacement, expect: Expect) -> Result<()> {
    if !crate::audio::same_sound(&r.original, &r.temp)? {
        return Err(tr("der Ton wäre verändert worden", "the sound would have been changed").into());
    }
    let Some((before, changes)) = expect else { return Ok(()) };
    let after = read(&r.temp)?;
    let lost = |name: &str| Err(format!("{} {name}", tr("beim Prüfen fehlte oder veränderte sich:", "missing or altered when checked:")));
    for (i, f) in FIELDS.iter().enumerate() {
        // The place for the year holds only the year in ID3v2.3; the day has its own frame.
        let short = |v: &str| if matches!(i, fields::YEAR | fields::ORIGINAL_YEAR) { id3v2::year_of(v).unwrap_or(v).to_string() } else { v.to_string() };
        let touched = changes.fields.iter().find(|(c, _)| *c == i).map(|(_, v)| v);
        // A field can also be reached through a free name.
        if touched.is_none() && changes.user.iter().any(|(k, _)| fields::by_key(k) == Some(i)) {
            continue;
        }
        let good = match touched {
            None => short(&after.values[i]) == short(&before.values[i]),
            // Numbers and switches of MP4 drop what they cannot hold.
            Some(_) if matches!(f.mp4, Mp4::Tempo | Mp4::Flag(_) | Mp4::Pair(_)) => true,
            Some(v) => v.trim().is_empty() || !after.values[i].is_empty(),
        };
        if !good {
            return lost(f.name());
        }
    }
    for (k, v) in &before.user {
        let touched = changes.user.iter().any(|(c, _)| c.eq_ignore_ascii_case(k));
        if !touched && !after.user.iter().any(|(a, b)| a.eq_ignore_ascii_case(k) && b == v) {
            return lost(k);
        }
    }
    let pictures = match &changes.pictures {
        None => after.pictures >= before.pictures,
        // APE has room for only one picture of each kind.
        Some(p) => after.kind.family() == Family::Ape || after.pictures == p.len(),
    };
    if pictures { Ok(()) } else { lost(tr("Bilder", "pictures")) }
}

/// Changes a copy of the file.
fn through_copy(path: &Path, settings: &WriteSettings, expect: Expect, change: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    replace(path, settings, expect, |old, new| {
        std::fs::copy(old, new).map_err(say)?;
        change(new)
    })
}

/// Stores new tags around unchanged audio. `old_front` is the size of the old ID3v2 tag.
fn store_around(path: &Path, front: &id3v2::Tag, old_front: u64, tail: &Tail, settings: &WriteSettings, expect: Expect) -> Result<()> {
    use std::io::Write;
    let head = front.to_bytes(old_front, settings.padding);
    let mut file = File::open(path).map_err(say)?;
    if head.len() as u64 == old_front {
        let mut old = vec![0; head.len()];
        file.read_exact(&mut old).map_err(say)?;
        if old == head && tail::read(&mut file).map_err(say)?.to_bytes() == tail.to_bytes() {
            return Ok(());
        }
    }
    drop(file);
    replace(path, settings, expect, |old, new| {
        let mut input = File::open(old).map_err(say)?;
        let mut output = File::create(new).map_err(say)?;
        output.write_all(&head).map_err(say)?;
        input.seek(SeekFrom::Start(old_front)).map_err(say)?;
        std::io::copy(&mut input.take(tail.start.saturating_sub(old_front)), &mut output).map_err(say)?;
        output.write_all(&tail.to_bytes()).map_err(say)
    })
}

/// Runs a change and looks after the date of the file.
fn dated(path: &Path, settings: &WriteSettings, work: impl FnOnce() -> Result<()>) -> Result<()> {
    let old = if settings.keep_date { std::fs::metadata(path).and_then(|m| m.modified()).ok() } else { None };
    work()?;
    if let Some(t) = old {
        File::options().write(true).open(path).and_then(|f| f.set_modified(t)).map_err(say)?;
    }
    if let Some(u) = &settings.undo {
        u.seal(path);
    }
    Ok(())
}

pub fn write(path: &Path, changes: &Changes, settings: &WriteSettings) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    dated(path, settings, || write_now(path, changes, settings))
}

fn write_now(path: &Path, changes: &Changes, settings: &WriteSettings) -> Result<()> {
    let kind = Kind::of(path).ok_or_else(unknown_type)?;
    let before = read(path)?;
    let expect = Some((&before, changes));
    match kind.family() {
        Family::Id3 | Family::Ape => {
            let mut file = File::open(path).map_err(say)?;
            let old_v2 = id3v2::read(&mut file).map_err(say)?;
            let old_front = old_v2.as_ref().map_or(0, |t| t.total);
            let mut tail = tail::read(&mut file).map_err(say)?;
            drop(file);

            // Everything known about the file afterwards, whichever tag it comes from.
            let mut values = before.values.clone();
            for (i, v) in &changes.fields {
                values[*i] = v.clone();
            }
            let changed = |i: usize| changes.fields.iter().any(|(c, _)| *c == i);
            let lang = language(&values);
            let mut every_user = before.user.clone();
            for (k, v) in &changes.user {
                every_user.retain(|(o, _)| !o.eq_ignore_ascii_case(k));
                if !v.is_empty() {
                    every_user.push((k.clone(), v.clone()));
                }
            }

            // MP3 and AAC: ID3v2 is the tag that counts. ID3v1 and APEv2 are never added; existing
            // ones follow, or go once their content is safe in ID3v2. In the other formats APEv2 counts.
            let is_id3 = kind.family() == Family::Id3;
            let drop_old = is_id3 && settings.remove_old;
            let ape_pics = tail.ape.as_deref().map(ape_pictures).unwrap_or_default();
            let new_v2 = old_v2.is_none();
            let mut v2 = old_v2.unwrap_or_else(|| id3v2::Tag::new(settings.version.major()));
            if is_id3 {
                // A tag that cannot be carried over without loss keeps its version.
                v2 = v2.in_version(settings.version.major()).unwrap_or(v2);
            }
            if is_id3 || !new_v2 {
                let own = from_id3v2(&v2);
                for (i, v) in values.iter().enumerate() {
                    if changed(i) || (!v.is_empty() && *v != own.values[i]) {
                        set_id3v2(&mut v2, i, v, &lang);
                    }
                }
                for (k, v) in &changes.user {
                    v2.set_user("TXXX", k, v);
                }
                if drop_old || new_v2 {
                    // Among them the volume adjustment (ReplayGain), which many programs keep in APEv2.
                    for (k, v) in every_user.iter().filter(|(k, _)| !own.user.iter().any(|(o, _)| o.eq_ignore_ascii_case(k))) {
                        v2.set_user("TXXX", k, v);
                    }
                }
                if let Some(p) = &changes.pictures {
                    v2.set_pictures(p);
                } else if is_id3 && (drop_old || v2.picture_count() == 0) {
                    let there = v2.pictures();
                    let more: Vec<Pic> = ape_pics.iter().filter(|p| !there.iter().any(|t| t.data == p.data)).cloned().collect();
                    v2.add_pictures(&more);
                }
            }

            if !is_id3 {
                let new = tail.ape.is_none();
                let every: Vec<(usize, String)> = values.iter().cloned().enumerate().filter(|(_, v)| !v.is_empty()).collect();
                for (i, v) in if new { &every } else { &changes.fields } {
                    set_ape(&mut tail, *i, v);
                }
                for (k, v) in if new { &every_user } else { &changes.user } {
                    tail.set_ape(k, v);
                }
                let list = match &changes.pictures {
                    Some(p) => Some(Cow::Borrowed(p.as_slice())),
                    None if new && before.pictures > 0 => Some(Cow::Owned(read_pictures(path)?)),
                    None => None,
                };
                if let Some(list) = list {
                    set_ape_pictures(tail.ape.get_or_insert_with(Vec::new), &list);
                }
            } else if drop_old {
                // Whatever has no place in ID3v2 stays where it is.
                if let Some(items) = &mut tail.ape {
                    items.retain(|i| i.is_binary() && !is_ape_cover(i));
                }
            } else if let Some(own) = tail.ape.as_deref().map(from_ape) {
                // A tag that holds nothing but the volume adjustment stays like that.
                if own.values.iter().any(|v| !v.is_empty()) {
                    for (i, v) in values.iter().enumerate() {
                        if changed(i) || (!own.values[i].is_empty() && own.values[i] != *v) {
                            set_ape(&mut tail, i, v);
                        }
                    }
                }
                for (k, v) in changes.user.iter().filter(|(k, _)| own.user.iter().any(|(o, _)| o.eq_ignore_ascii_case(k))) {
                    tail.set_ape(k, v);
                }
                if let (Some(p), false, Some(items)) = (&changes.pictures, ape_pics.is_empty(), &mut tail.ape) {
                    set_ape_pictures(items, p);
                }
            }
            if tail.ape.as_ref().is_some_and(Vec::is_empty) {
                tail.ape = None;
            }

            if drop_old {
                tail.id3v1 = None;
            } else if let Some(t) = &mut tail.id3v1 {
                for i in BASIC {
                    if changed(i) || (!values[i].is_empty() && fits_id3v1(i, &values[i])) {
                        set_id3v1(t, i, &values[i]);
                    }
                }
            }
            if changed(fields::LYRICS) {
                // The new text is in the main tag; the old block would contradict it.
                tail.lyrics3 = None;
            }
            store_around(path, &v2, old_front, &tail, settings, expect)
        }
        Family::Vorbis => {
            let mut f = Ogg::open(path, kind)?;
            let c = f.comments_mut();
            for (i, v) in &changes.fields {
                set_vorbis(c, FIELDS[*i].vorbis, FIELDS[*i].also, v);
            }
            for (k, v) in &changes.user {
                set_vorbis(c, k, &[], v);
            }
            if let Some(p) = &changes.pictures {
                f.set_pictures(p)?;
            }
            through_copy(path, settings, expect, |copy| f.save(copy))
        }
        Family::Mp4 => {
            let mut f = open_mp4(path)?;
            let mut tag = f.remove_ilst().unwrap_or_default();
            for (i, v) in &changes.fields {
                set_mp4(&mut tag, *i, v);
            }
            for (k, v) in &changes.user {
                set_mp4_free(&mut tag, k, v);
            }
            if let Some(list) = &changes.pictures {
                tag.remove_pictures();
                list.iter().for_each(|p| tag.insert_picture(to_picture(p)));
            }
            f.set_ilst(tag);
            through_copy(path, settings, expect, |copy| f.save_to_path(copy, WriteOptions::new()).map_err(say))
        }
    }
}

/// Removes whole tags; `which` is in the order of `TAG_NAMES`.
pub fn remove_tags(path: &Path, which: [bool; 6], settings: &WriteSettings) -> Result<()> {
    let kind = Kind::of(path).ok_or_else(unknown_type)?;
    dated(path, settings, || match kind.family() {
        Family::Id3 | Family::Ape => {
            let mut file = File::open(path).map_err(say)?;
            let mut v2 = id3v2::read(&mut file).map_err(say)?.unwrap_or_else(|| id3v2::Tag::new(3));
            let old_front = v2.total;
            let mut tail = tail::read(&mut file).map_err(say)?;
            drop(file);
            if which[V1] {
                tail.id3v1 = None;
            }
            if which[LYR] {
                tail.lyrics3 = None;
            }
            if which[APE] {
                tail.ape = None;
            }
            if which[V2] {
                v2.frames.clear();
            }
            store_around(path, &v2, old_front, &tail, settings, None)
        }
        Family::Vorbis if which[VORBIS] => {
            let mut f = Ogg::open(path, kind)?;
            f.set_pictures(&[])?;
            f.comments_mut().take_items().for_each(drop);
            through_copy(path, settings, None, |copy| {
                if kind == Kind::Flac {
                    // An empty list is skipped when saving, so the block is removed by name.
                    return lofty::tag::TagType::VorbisComments.remove_from_path(copy, WriteOptions::new()).map_err(say);
                }
                f.save(copy)
            })
        }
        Family::Mp4 if which[MP4] => {
            through_copy(path, settings, None, |copy| lofty::tag::TagType::Mp4Ilst.remove_from_path(copy, WriteOptions::new()).map_err(say))
        }
        _ => Ok(()),
    })
}

/// Writes the ID3v2 tag again with the given padding.
pub fn reset_padding(path: &Path, settings: &WriteSettings) -> Result<()> {
    dated(path, settings, || {
        let mut file = File::open(path).map_err(say)?;
        let Some(v2) = id3v2::read(&mut file).map_err(say)? else { return Ok(()) };
        let tail = tail::read(&mut file).map_err(say)?;
        drop(file);
        let head = v2.to_bytes(0, settings.padding);
        if head.len() as u64 == v2.total {
            return Ok(());
        }
        replace(path, settings, None, |old, new| {
            use std::io::Write;
            let mut input = File::open(old).map_err(say)?;
            let mut output = File::create(new).map_err(say)?;
            output.write_all(&head).map_err(say)?;
            input.seek(SeekFrom::Start(v2.total)).map_err(say)?;
            std::io::copy(&mut input.take(tail.start - v2.total), &mut output).map_err(say)?;
            output.write_all(&tail.to_bytes()).map_err(say)
        })
    })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sync {
    /// ID3v1 → ID3v2
    OldToNew,
    /// ID3v2 → ID3v1
    NewToOld,
}

/// Copies values between the two ID3 kinds, only filling `only_empty` gaps if asked,
/// and removes the source when `remove_source` is set.
pub fn sync_id3(path: &Path, direction: Sync, only_empty: bool, remove_source: bool, settings: &WriteSettings) -> Result<()> {
    if Kind::of(path).map(Kind::family) != Some(Family::Id3) {
        return Ok(());
    }
    dated(path, settings, || {
        let mut file = File::open(path).map_err(say)?;
        let old = id3v2::read(&mut file).map_err(say)?;
        let old_front = old.as_ref().map_or(0, |t| t.total);
        let mut tail = tail::read(&mut file).map_err(say)?;
        drop(file);
        let mut v2 = old.clone().unwrap_or_else(|| id3v2::Tag::new(settings.version.major()));
        v2 = v2.in_version(settings.version.major()).unwrap_or(v2);
        let new_values = from_id3v2(&v2).values;
        let old_values = from_id3v1(&tail.id3v1.clone().unwrap_or(Id3v1 { genre: 255, ..Default::default() })).values;
        match direction {
            Sync::OldToNew => {
                if tail.id3v1.is_none() {
                    return Ok(());
                }
                let lang = language(&new_values);
                for i in BASIC {
                    if !old_values[i].is_empty() && (!only_empty || new_values[i].is_empty()) {
                        set_id3v2(&mut v2, i, &old_values[i], &lang);
                    }
                }
                if remove_source {
                    tail.id3v1 = None;
                }
            }
            Sync::NewToOld => {
                if old.is_none() {
                    return Ok(());
                }
                let t = tail.id3v1.get_or_insert_with(|| Id3v1 { genre: 255, ..Default::default() });
                for i in BASIC {
                    if !new_values[i].is_empty() && (!only_empty || old_values[i].is_empty()) {
                        set_id3v1(t, i, &new_values[i]);
                    }
                }
                if remove_source {
                    v2.frames.clear();
                }
            }
        }
        store_around(path, &v2, old_front, &tail, settings, None)
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::process::Command;

    /// One second of sound in every format the tools on this computer can make.
    pub fn samples(name: &str) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("consigliere-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        for (file, extra) in [
            ("a.mp3", vec![]),
            ("a.flac", vec![]),
            ("a.m4a", vec![]),
            ("a.aac", vec![]),
            ("a.ogg", vec!["-c:a", "libvorbis"]),
            ("a.opus", vec!["-c:a", "libopus"]),
            ("a.spx", vec!["-c:a", "libspeex", "-ar", "16000", "-ac", "1"]),
            ("a.wv", vec![]),
            ("a.tta", vec![]),
        ] {
            let p = dir.join(file);
            let ok = Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1", "-ac", "2"])
                .args(&extra)
                .arg(&p)
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                files.push(p);
            } else {
                eprintln!("not tested, ffmpeg cannot make it: {file}");
            }
        }
        // Formats without an encoder here: a header that is right, followed by filler.
        let mut ofr = b"OFR \x0f\0\0\0".to_vec();
        ofr.extend(88200u32.to_le_bytes());
        ofr.extend([0, 0, 3, 1]);
        ofr.extend(44100u32.to_le_bytes());
        ofr.extend([0; 400]);
        std::fs::write(dir.join("a.ofr"), ofr).unwrap();
        files.push(dir.join("a.ofr"));
        (dir, files)
    }

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0,
        0x90, 0x77, 0x53, 0xde, 0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn every_field_survives_in_every_format() {
        let (dir, files) = samples("fields");
        for p in &files {
            let sum = crate::audio::checksum(p).unwrap();
            let want: Vec<String> = FIELDS
                .iter()
                .map(|f| match f.code {
                    "R" => "3/12".into(),
                    "DI" => "1/2".into(),
                    "Y" | "OY" => "1987".into(),
                    "BP" => "128".into(),
                    "CP" => "1".into(),
                    "G" => "Jazz".into(),
                    "N" => "deu".into(),
                    "IP" => "Produktion: Ä; Mischung: B".into(),
                    c if c.starts_with('W') => format!("https://example.org/{c}"),
                    c => format!("Wert {c} äöü €"),
                })
                .collect();
            let changes = Changes {
                fields: want.iter().cloned().enumerate().collect(),
                user: vec![("Eigenes".into(), "Größe 東京".into())],
                pictures: Some(vec![Pic { kind: 3, mime: "image/png".into(), description: "Vorne".into(), data: PNG.to_vec() }]),
            };
            write(p, &changes, &WriteSettings::default()).unwrap();
            let r = read(p).unwrap();
            for (i, f) in FIELDS.iter().enumerate() {
                assert_eq!(r.values[i], want[i], "{} {}", p.display(), f.code);
            }
            assert!(r.user.iter().any(|(k, v)| k.eq_ignore_ascii_case("Eigenes") && v == "Größe 東京"), "{} {:?}", p.display(), r.user);
            let pics = read_pictures(p).unwrap();
            assert_eq!((r.pictures, pics.len()), (1, 1), "{}", p.display());
            assert_eq!(pics[0].data, PNG, "{}", p.display());
            assert_eq!(crate::audio::checksum(p).unwrap(), sum, "sound changed: {}", p.display());
            assert!((900..1200).contains(&r.audio.ms), "{} {:?}", p.display(), r.audio);
            assert_eq!(r.audio.mode.is_empty(), false, "{}", p.display());

            // Removing one value leaves the others alone.
            let less = Changes { fields: vec![(fields::ARTIST, String::new()), (fields::COMMENT, String::new())], ..Default::default() };
            write(p, &less, &WriteSettings::default()).unwrap();
            let r = read(p).unwrap();
            assert_eq!(r.values[fields::ARTIST], "", "{}", p.display());
            assert_eq!(r.values[fields::COMMENT], "", "{}", p.display());
            assert_eq!(r.values[fields::TITLE], want[fields::TITLE], "{}", p.display());
            assert_eq!(r.pictures, 1, "{}", p.display());

            remove_tags(p, [true; 6], &WriteSettings::default()).unwrap();
            let r = read(p).unwrap();
            assert!(r.values.iter().all(|v| v.is_empty()), "{} {:?}", p.display(), r.values);
            assert_eq!(r.pictures, 0, "{}", p.display());
            assert_eq!(crate::audio::checksum(p).unwrap(), sum, "sound changed: {}", p.display());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn id3_modes_and_sync() {
        let (dir, _) = samples("sync");
        let p = dir.join("a.mp3");
        remove_tags(&p, [true; 6], &WriteSettings::default()).unwrap();
        let title = Changes { fields: vec![(fields::TITLE, "Alt".into()), (fields::TRACK, "4/9".into())], ..Default::default() };
        write(&p, &title, &WriteSettings::default()).unwrap();
        // ID3v1 comes only by an express command.
        assert_eq!(read(&p).unwrap().tags, [false, false, true, false, false, false]);
        sync_id3(&p, Sync::NewToOld, false, true, &WriteSettings::default()).unwrap();
        let r = read(&p).unwrap();
        assert_eq!((r.tags[V1], r.tags[V2]), (true, false));
        assert_eq!(r.values[fields::TRACK], "4");
        sync_id3(&p, Sync::OldToNew, false, true, &WriteSettings::default()).unwrap();
        let r = read(&p).unwrap();
        assert_eq!((r.tags[V1], r.tags[V2]), (false, true));
        assert_eq!(r.values[fields::TITLE], "Alt");
        reset_padding(&p, &WriteSettings { padding: 1000, ..Default::default() }).unwrap();
        assert_eq!(read(&p).unwrap().values[fields::TITLE], "Alt");
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// Puts tags around the sound of an MP3 file.
    fn dress(p: &Path, front: &id3v2::Tag, tail: Tail) {
        let mut f = File::open(p).unwrap();
        let from = id3v2::size_at_start(&mut f).unwrap();
        let old = tail::read(&mut f).unwrap();
        let mut out = front.to_bytes(0, 100);
        f.seek(SeekFrom::Start(from)).unwrap();
        f.take(old.start - from).read_to_end(&mut out).unwrap();
        out.extend(tail.to_bytes());
        std::fs::write(p, out).unwrap();
    }

    fn parts(p: &Path) -> (id3v2::Tag, Tail) {
        let mut f = File::open(p).unwrap();
        (id3v2::read(&mut f).unwrap().unwrap(), tail::read(&mut f).unwrap())
    }

    #[test]
    fn old_tags_of_mp3_follow_or_go() {
        let (dir, _) = samples("old");
        let p = dir.join("a.mp3");
        let picture = |n: u8| Pic { kind: n, mime: "image/png".into(), description: String::new(), data: [PNG, &[n]].concat() };
        let mut front = id3v2::Tag::new(4);
        front.set_text("TIT2", "Neu");
        front.set_date("1987-05-31");
        front.set_pictures(&[picture(4)]);
        front.frames.push(id3v2::Frame { id: *b"UFID", flags: [0; 2], data: vec![b'x', 0, 1, 2] });
        let mut tail = Tail { id3v1: Some(Id3v1 { title: "Alt".into(), artist: "Nur alt".into(), genre: 17, ..Default::default() }), ..Default::default() };
        for (k, v) in [("Title", "Auch alt"), ("Composer", "Nur APE"), ("REPLAYGAIN_TRACK_GAIN", "-7.10 dB"), ("MP3GAIN_MINMAX", "089,196")] {
            tail.set_ape(k, v);
        }
        let items = tail.ape.as_mut().unwrap();
        set_ape_pictures(items, &[picture(3)]);
        items.push(ApeItem { key: "Fremd".into(), flags: 2, value: vec![0, 1, 2] });
        dress(&p, &front, tail);
        let bytes = std::fs::read(&p).unwrap();
        let sum = crate::audio::checksum(&p).unwrap();
        let change = Changes { fields: vec![(fields::ALBUM, "Größe 東京".into())], ..Default::default() };

        // Kept in step.
        let undo = Arc::new(Undo::new());
        write(&p, &change, &WriteSettings { undo: Some(undo.clone()), ..Default::default() }).unwrap();
        let (v2, tail) = parts(&p);
        assert_eq!(v2.major, 3);
        assert_eq!(["TIT2", "TPE1", "TCOM", "TALB", "TYER", "TDAT", "TCON"].map(|id| v2.text(id).unwrap()), ["Neu", "Nur alt", "Nur APE", "Größe 東京", "1987", "3105", "Rock"]);
        assert!(v2.frames.iter().any(|f| &f.id == b"UFID" && f.data == [b'x', 0, 1, 2]));
        let v1 = tail.id3v1.unwrap();
        assert_eq!((v1.title.as_str(), v1.artist.as_str(), v1.genre), ("Neu", "Nur alt", 17));
        let ape = from_ape(tail.ape.as_ref().unwrap());
        assert_eq!([fields::TITLE, fields::ALBUM].map(|f| ape.values[f].as_str()), ["Neu", "Größe 東京"]);
        assert_eq!(ape.user.len(), 2);

        // Taken back, byte for byte.
        undo.entries()[0].restore().unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), bytes);

        // Removed; nothing in them gets lost.
        write(&p, &change, &WriteSettings { remove_old: true, version: Id3Version::V24, ..Default::default() }).unwrap();
        let (v2, tail) = parts(&p);
        assert_eq!((v2.major, v2.text("TDRC").unwrap().as_str()), (4, "1987-05-31"));
        assert!(tail.id3v1.is_none());
        assert_eq!(tail.ape.unwrap().iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["Fremd"]);
        assert_eq!(v2.text("TPE1").unwrap(), "Nur alt");
        assert_eq!(v2.user("TXXX"), [("REPLAYGAIN_TRACK_GAIN".to_string(), "-7.10 dB".to_string()), ("MP3GAIN_MINMAX".to_string(), "089,196".to_string())]);
        assert_eq!(v2.pictures().iter().map(|p| p.kind).collect::<Vec<_>>(), [4, 3]);
        assert_eq!(crate::audio::checksum(&p).unwrap(), sum);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tags_are_compared_as_far_as_they_reach() {
        let (dir, _) = samples("sides");
        let p = dir.join("a.mp3");
        let long = "Ein ziemlich langer Titel mit mehr als dreißig Zeichen";
        let mut front = id3v2::Tag::new(3);
        front.set_text("TIT2", long);
        front.set_text("TPE1", "Richtig");
        front.set_date("1987-05-31");
        let mut old = Id3v1 { artist: "Falsch".into(), year: "1987".into(), genre: 255, ..Default::default() };
        set_id3v1(&mut old, fields::TITLE, long);
        let mut tail = Tail { id3v1: Some(old), ..Default::default() };
        tail.set_ape("Year", "1988");
        tail.set_ape("Album", "Nur hier");
        dress(&p, &front, tail);
        let list = sides(&p).unwrap();
        assert_eq!(list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["ID3v2.3", "APEv2", "ID3v1"]);
        let now = read(&p).unwrap().values;
        let differ: Vec<(usize, &str)> =
            (0..fields::count()).flat_map(|f| list.iter().filter(|s| !s.agrees(f, &now[f])).map(|s| (f, s.name.as_str())).collect::<Vec<_>>()).collect();
        assert_eq!(differ, [(fields::ARTIST, "ID3v1"), (fields::YEAR, "APEv2")]);
        assert!(sides(&dir.join("a.flac")).unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_change_can_be_taken_back() {
        let (dir, files) = samples("undo");
        for p in &files {
            let first = std::fs::read(p).unwrap();
            let undo = Arc::new(Undo::new());
            let ws = WriteSettings { undo: Some(undo.clone()), ..Default::default() };
            let big = Pic { kind: 3, mime: "image/png".into(), description: String::new(), data: PNG.repeat(4000) };
            let changes = Changes { fields: vec![(fields::TITLE, "Größe".into())], user: vec![("Eigenes".into(), "1".into())], pictures: Some(vec![big]) };
            write(p, &changes, &ws).unwrap_or_else(|e| panic!("{} {e}", p.display()));
            let second = std::fs::read(p).unwrap_or_else(|e| panic!("{} {e}", p.display()));
            remove_tags(p, [true; 6], &ws).unwrap();
            assert_ne!(std::fs::read(p).unwrap(), second);
            let steps = undo.entries();
            assert_eq!(steps.len(), 2, "{}", p.display());
            // The sound is not stored a second time.
            assert!(undo.bytes() < 3 * PNG.len() as u64 * 4000 + 20_000, "{} {}", p.display(), undo.bytes());
            steps[1].restore().unwrap();
            assert_eq!(std::fs::read(p).unwrap(), second, "{}", p.display());
            // The state in between is sealed for the first step only if nothing else touched the file.
            undo.seal(p);
            undo.entries()[0].restore().unwrap();
            assert_eq!(std::fs::read(p).unwrap(), first, "{}", p.display());

            write(p, &changes, &ws).unwrap();
            let mut foreign = std::fs::read(p).unwrap();
            foreign.push(0);
            std::fs::write(p, &foreign).unwrap();
            assert!(undo.entries().last().unwrap().restore().is_err());
            assert_eq!(std::fs::read(p).unwrap(), foreign);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), files.len(), "something was left behind");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_with_other_sound_is_never_accepted() {
        let (dir, files) = samples("sound");
        for p in &files {
            let first = std::fs::read(p).unwrap();
            // The last byte of the sound; what follows it are tags or lists of places.
            let (from, len) = *crate::audio::ranges(p).unwrap().last().unwrap();
            let e = through_copy(p, &WriteSettings::default(), None, |copy| {
                let mut b = first.clone();
                b[(from + len - 1) as usize] ^= 1;
                std::fs::write(copy, b).map_err(say)
            });
            assert!(e.is_err(), "{}", p.display());
            assert_eq!(std::fs::read(p).unwrap(), first);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn foreign_parts_of_flac_and_mp4_stay() {
        let (dir, _) = samples("foreign");
        let title = Changes { fields: vec![(fields::TITLE, "Größe".into())], ..Default::default() };
        // FLAC: a block of another program and a cue sheet behind the first block.
        let p = dir.join("a.flac");
        let mut b = std::fs::read(&p).unwrap();
        let app = [&[2u8, 0, 0, 8][..], b"TESTwxyz"].concat();
        b.splice(42..42, app.iter().copied());
        std::fs::write(&p, &b).unwrap();
        write(&p, &title, &WriteSettings::default()).unwrap();
        let after = std::fs::read(&p).unwrap();
        assert_eq!(after[8..42], b[8..42], "stream info");
        assert!(after.windows(app.len() - 4).any(|w| w == &app[4..]), "foreign block lost");

        // MP4: items this program does not know.
        let p = dir.join("a.m4a");
        let mut f = open_mp4(&p).unwrap();
        let mut tag = f.remove_ilst().unwrap_or_default();
        tag.insert(Atom::new(AtomIdent::Fourcc(*b"stik"), AtomData::Unknown { code: DataType::BeSignedInteger, data: vec![9] }));
        tag.insert(Atom::new(AtomIdent::Fourcc(*b"zzzz"), AtomData::Unknown { code: DataType::Reserved, data: vec![1, 2, 3] }));
        let own = AtomIdent::Freeform { mean: Cow::Borrowed("org.example"), name: Cow::Borrowed("Eigen") };
        tag.insert(Atom::new(own.clone(), AtomData::UTF8("bleibt".into())));
        f.set_ilst(tag);
        f.save_to_path(&p, WriteOptions::new()).unwrap();
        write(&p, &title, &WriteSettings::default()).unwrap();
        let f = open_mp4(&p).unwrap();
        for id in [AtomIdent::Fourcc(*b"stik"), AtomIdent::Fourcc(*b"zzzz"), own] {
            assert!(f.ilst().unwrap().get(&id).is_some(), "{id:?} lost");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
