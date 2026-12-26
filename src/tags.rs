//! One view of the metadata of every supported format.
//!
//! `read` collects the values of all tags in a file into one list ordered like
//! `fields::FIELDS`; `write` changes only the fields it is told to change.

use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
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
    fn of(path: &Path) -> Option<Kind> {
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

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Id3Mode {
    Both,
    OnlyV1,
    OnlyV2,
}

#[derive(Clone, Debug)]
pub struct WriteSettings {
    pub id3: Id3Mode,
    pub padding: usize,
    pub keep_date: bool,
}

impl Default for WriteSettings {
    fn default() -> Self {
        WriteSettings { id3: Id3Mode::Both, padding: 256, keep_date: false }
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
        .filter(|i| i.is_binary() && i.key.to_lowercase().starts_with("cover art"))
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
        Family::Mp4 => open_mp4(path)?.ilst().and_then(|t| t.pictures().map(|p| p.map(from_picture).collect())).unwrap_or_default(),
    })
}

// ---------------------------------------------------------------- writing

fn language(values: &[String]) -> String {
    values[fields::LANGUAGE].to_lowercase()
}

fn set_id3v2(tag: &mut id3v2::Tag, field: usize, value: &str, lang: &str) {
    match FIELDS[field].id3 {
        Id3::Text(id @ ("TYER" | "TORY")) => {
            let new = if id == "TYER" { "TDRC" } else { "TDOR" };
            tag.remove(new);
            tag.remove(id);
            if id == "TYER" {
                // Day and time of an older date would no longer fit the new year.
                tag.remove("TDAT");
                tag.remove("TIME");
            }
            tag.set_text(if tag.major == 4 { new } else { id }, value);
        }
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
        let name = original.file_name().unwrap_or_default().to_string_lossy();
        let temp = original.with_file_name(format!(".consigliere-{}-{name}", std::process::id()));
        Ok(Replacement { original, temp })
    }

    fn finish(self) -> Result<()> {
        let rights = std::fs::metadata(&self.original).map_err(say)?.permissions();
        std::fs::set_permissions(&self.temp, rights).map_err(say)?;
        File::open(&self.temp).and_then(|f| f.sync_all()).map_err(say)?;
        std::fs::rename(&self.temp, &self.original).map_err(say)
    }
}

impl Drop for Replacement {
    fn drop(&mut self) {
        // Gone already after `finish`; otherwise this clears a half-written copy.
        let _ = std::fs::remove_file(&self.temp);
    }
}

/// Changes the file through a copy.
fn through_copy(path: &Path, change: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let r = Replacement::new(path)?;
    std::fs::copy(&r.original, &r.temp).map_err(say)?;
    change(&r.temp)?;
    r.finish()
}

/// Stores new tags around unchanged audio. `old_front` is the size of the old ID3v2 tag.
fn store_around(path: &Path, front: &id3v2::Tag, old_front: u64, tail: &Tail, padding: usize) -> Result<()> {
    let head = front.to_bytes(old_front, padding);
    if head.len() as u64 == old_front {
        let mut file = File::options().read(true).write(true).open(path).map_err(say)?;
        let current = tail::read(&mut file).map_err(say)?;
        if head.is_empty() || {
            let mut old = vec![0; head.len()];
            file.seek(SeekFrom::Start(0)).map_err(say)?;
            file.read_exact(&mut old).map_err(say)?;
            old == head
        } {
            if current.to_bytes() == tail.to_bytes() {
                return Ok(());
            }
        } else {
            use std::io::Write;
            file.seek(SeekFrom::Start(0)).map_err(say)?;
            file.write_all(&head).map_err(say)?;
        }
        return tail.write(&mut file).map_err(say);
    }
    let r = Replacement::new(path)?;
    let mut input = File::open(&r.original).map_err(say)?;
    let mut output = File::create(&r.temp).map_err(say)?;
    use std::io::Write;
    output.write_all(&head).map_err(say)?;
    input.seek(SeekFrom::Start(old_front)).map_err(say)?;
    std::io::copy(&mut input.take(tail.start.saturating_sub(old_front)), &mut output).map_err(say)?;
    output.write_all(&tail.to_bytes()).map_err(say)?;
    drop(output);
    r.finish()
}

fn keep_date<T>(path: &Path, on: bool, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let old = if on { std::fs::metadata(path).and_then(|m| m.modified()).ok() } else { None };
    let out = work()?;
    if let Some(t) = old {
        File::options().write(true).open(path).and_then(|f| f.set_modified(t)).map_err(say)?;
    }
    Ok(out)
}

pub fn write(path: &Path, changes: &Changes, settings: &WriteSettings) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    keep_date(path, settings.keep_date, || write_now(path, changes, settings))
}

fn write_now(path: &Path, changes: &Changes, settings: &WriteSettings) -> Result<()> {
    let kind = Kind::of(path).ok_or_else(unknown_type)?;
    match kind.family() {
        Family::Id3 | Family::Ape => {
            let mut file = File::open(path).map_err(say)?;
            let old_v2 = id3v2::read(&mut file).map_err(say)?;
            let old_front = old_v2.as_ref().map_or(0, |t| t.total);
            let mut tail = tail::read(&mut file).map_err(say)?;
            drop(file);

            // Everything known about the file, to fill tags that are created now.
            let before = read(path)?;
            let mut values = before.values;
            for (i, v) in &changes.fields {
                values[*i] = v.clone();
            }
            let lang = language(&values);
            let every: Vec<(usize, String)> = values.iter().cloned().enumerate().filter(|(_, v)| !v.is_empty()).collect();
            let mut every_user = before.user;
            for (k, v) in &changes.user {
                every_user.retain(|(o, _)| !o.eq_ignore_ascii_case(k));
                if !v.is_empty() {
                    every_user.push((k.clone(), v.clone()));
                }
            }

            let is_id3 = kind.family() == Family::Id3;
            let use_v1 = tail.id3v1.is_some() || (is_id3 && settings.id3 != Id3Mode::OnlyV2);
            let use_v2 = old_v2.is_some() || (is_id3 && settings.id3 != Id3Mode::OnlyV1);
            // In the "only one kind" modes the other kind stays as it is.
            let touch_v1 = use_v1 && !(is_id3 && settings.id3 == Id3Mode::OnlyV2);
            let touch_v2 = use_v2 && !(is_id3 && settings.id3 == Id3Mode::OnlyV1);
            let use_ape = tail.ape.is_some() || !is_id3;

            let mut v2 = old_v2.clone().unwrap_or_else(|| id3v2::Tag::new(3));
            if touch_v2 {
                let new = old_v2.is_none();
                for (i, v) in if new { &every } else { &changes.fields } {
                    set_id3v2(&mut v2, *i, v, &lang);
                }
                for (k, v) in if new { &every_user } else { &changes.user } {
                    v2.set_user("TXXX", k, v);
                }
                if let Some(p) = &changes.pictures {
                    v2.set_pictures(p);
                } else if new && before.pictures > 0 {
                    v2.set_pictures(&read_pictures(path)?);
                }
            }
            if use_ape {
                let new = tail.ape.is_none();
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
                    let items = tail.ape.get_or_insert_with(Vec::new);
                    items.retain(|i| !(i.is_binary() && i.key.to_lowercase().starts_with("cover art")));
                    for p in list.iter() {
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
                if tail.ape.as_ref().is_some_and(Vec::is_empty) {
                    tail.ape = None;
                }
            }
            if touch_v1 {
                let new = tail.id3v1.is_none();
                let t = tail.id3v1.get_or_insert_with(|| Id3v1 { genre: 255, ..Default::default() });
                for (i, v) in if new { &every } else { &changes.fields } {
                    set_id3v1(t, *i, v);
                }
            }
            if changes.fields.iter().any(|(i, _)| *i == fields::LYRICS) && (touch_v2 || use_ape) {
                // The new text is in the main tag; the old block would contradict it.
                tail.lyrics3 = None;
            }
            store_around(path, &v2, old_front, &tail, settings.padding)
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
            through_copy(path, |copy| f.save(copy))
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
            through_copy(path, |copy| f.save_to_path(copy, WriteOptions::new()).map_err(say))
        }
    }
}

/// Removes whole tags; `which` is in the order of `TAG_NAMES`.
pub fn remove_tags(path: &Path, which: [bool; 6], settings: &WriteSettings) -> Result<()> {
    let kind = Kind::of(path).ok_or_else(unknown_type)?;
    keep_date(path, settings.keep_date, || match kind.family() {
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
            store_around(path, &v2, old_front, &tail, settings.padding)
        }
        Family::Vorbis if which[VORBIS] => {
            let mut f = Ogg::open(path, kind)?;
            f.set_pictures(&[])?;
            f.comments_mut().take_items().for_each(drop);
            through_copy(path, |copy| {
                if kind == Kind::Flac {
                    // An empty list is skipped when saving, so the block is removed by name.
                    return lofty::tag::TagType::VorbisComments.remove_from_path(copy, WriteOptions::new()).map_err(say);
                }
                f.save(copy)
            })
        }
        Family::Mp4 if which[MP4] => {
            through_copy(path, |copy| lofty::tag::TagType::Mp4Ilst.remove_from_path(copy, WriteOptions::new()).map_err(say))
        }
        _ => Ok(()),
    })
}

/// Writes the ID3v2 tag again with the given padding.
pub fn reset_padding(path: &Path, settings: &WriteSettings) -> Result<()> {
    keep_date(path, settings.keep_date, || {
        let mut file = File::open(path).map_err(say)?;
        let Some(v2) = id3v2::read(&mut file).map_err(say)? else { return Ok(()) };
        let tail = tail::read(&mut file).map_err(say)?;
        drop(file);
        let head = v2.to_bytes(0, settings.padding);
        if head.len() as u64 == v2.total {
            return Ok(());
        }
        let r = Replacement::new(path)?;
        let mut input = File::open(&r.original).map_err(say)?;
        let mut output = File::create(&r.temp).map_err(say)?;
        use std::io::Write;
        output.write_all(&head).map_err(say)?;
        input.seek(SeekFrom::Start(v2.total)).map_err(say)?;
        std::io::copy(&mut input.take(tail.start - v2.total), &mut output).map_err(say)?;
        output.write_all(&tail.to_bytes()).map_err(say)?;
        drop(output);
        r.finish()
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
    keep_date(path, settings.keep_date, || {
        let mut file = File::open(path).map_err(say)?;
        let old = id3v2::read(&mut file).map_err(say)?;
        let old_front = old.as_ref().map_or(0, |t| t.total);
        let mut tail = tail::read(&mut file).map_err(say)?;
        drop(file);
        let mut v2 = old.clone().unwrap_or_else(|| id3v2::Tag::new(3));
        let new_values = from_id3v2(&v2).values;
        let old_values = from_id3v1(&tail.id3v1.clone().unwrap_or(Id3v1 { genre: 255, ..Default::default() })).values;
        let basic = [fields::TITLE, fields::ARTIST, fields::ALBUM, fields::YEAR, fields::COMMENT, fields::TRACK, fields::GENRE];
        match direction {
            Sync::OldToNew => {
                if tail.id3v1.is_none() {
                    return Ok(());
                }
                let lang = language(&new_values);
                for i in basic {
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
                for i in basic {
                    if !new_values[i].is_empty() && (!only_empty || old_values[i].is_empty()) {
                        set_id3v1(t, i, &new_values[i]);
                    }
                }
                if remove_source {
                    v2.frames.clear();
                }
            }
        }
        store_around(path, &v2, old_front, &tail, settings.padding)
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
        write(&p, &title, &WriteSettings { id3: Id3Mode::OnlyV1, ..Default::default() }).unwrap();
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
}
