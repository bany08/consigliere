//! The library: a stored list of all imported files with playlists and saved searches.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::fields::{self, FIELDS};
use crate::filter::Preset;
use crate::i18n::tr;
use crate::tags::{Audio, FileData, Kind};

/// Stored form of a file. Fields are kept by their code so the order of the
/// field table can change later.
#[derive(Clone, Serialize, Deserialize)]
struct Stored {
    path: PathBuf,
    kind: Kind,
    values: BTreeMap<String, String>,
    #[serde(default)]
    user: Vec<(String, String)>,
    #[serde(default)]
    pictures: usize,
    tags: [bool; 6],
    audio: Audio,
    size: u64,
    tag_size: u64,
    modified: u64,
}

fn seconds(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl From<&FileData> for Stored {
    fn from(f: &FileData) -> Self {
        Stored {
            path: f.path.clone(),
            kind: f.kind,
            values: FIELDS.iter().zip(&f.values).filter(|(_, v)| !v.is_empty()).map(|(d, v)| (d.code.to_string(), v.clone())).collect(),
            user: f.user.clone(),
            pictures: f.pictures,
            tags: f.tags,
            audio: f.audio.clone(),
            size: f.size,
            tag_size: f.tag_size,
            modified: seconds(f.modified),
        }
    }
}

impl From<Stored> for FileData {
    fn from(s: Stored) -> Self {
        let mut values = vec![String::new(); fields::count()];
        for (code, v) in s.values {
            if let Some(i) = fields::by_code(&code) {
                values[i] = v;
            }
        }
        FileData {
            path: s.path,
            kind: s.kind,
            values,
            user: s.user,
            pictures: s.pictures,
            tags: s.tags,
            audio: s.audio,
            size: s.size,
            tag_size: s.tag_size,
            modified: UNIX_EPOCH + Duration::from_secs(s.modified),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    files: Vec<Stored>,
    #[serde(default)]
    playlists: Vec<Playlist>,
    #[serde(default)]
    searches: Vec<Preset>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Playlist {
    pub name: String,
    pub files: Vec<PathBuf>,
}

#[derive(Default)]
pub struct Library {
    pub files: Vec<FileData>,
    pub playlists: Vec<Playlist>,
    pub searches: Vec<Preset>,
    /// Something changed since the last save.
    pub changed: bool,
    /// Raised with every change so that views know when to rebuild.
    pub version: u64,
}

pub fn write_safely(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temp = path.with_extension("new");
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, path)
}

impl Library {
    /// A file that cannot be read is reported, never replaced by an empty library.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = match std::fs::read(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Library::default()),
            Err(e) => return Err(e.to_string()),
        };
        let s: Saved = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
        Ok(Library { files: s.files.into_iter().map(Into::into).collect(), playlists: s.playlists, searches: s.searches, changed: false, version: 1 })
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let s = Saved { files: self.files.iter().map(Into::into).collect(), playlists: self.playlists.clone(), searches: self.searches.clone() };
        let text = serde_json::to_vec(&s).map_err(|e| e.to_string())?;
        write_safely(path, &text).map_err(|e| e.to_string())?;
        self.changed = false;
        Ok(())
    }

    pub fn touch(&mut self) {
        self.changed = true;
        self.version += 1;
    }

    /// Path → (size, date) of everything known, so unchanged files are not read again.
    pub fn known(&self) -> HashMap<PathBuf, (u64, u64)> {
        self.files.iter().map(|f| (f.path.clone(), (f.size, seconds(f.modified)))).collect()
    }

    pub fn put(&mut self, new: Vec<FileData>) {
        let mut at: HashMap<PathBuf, usize> = self.files.iter().enumerate().map(|(i, f)| (f.path.clone(), i)).collect();
        for f in new {
            match at.get(&f.path) {
                Some(&i) => self.files[i] = f,
                None => {
                    at.insert(f.path.clone(), self.files.len());
                    self.files.push(f);
                }
            }
        }
        self.touch();
    }

    /// Follows changes made while editing; files not in the library stay out.
    pub fn follow(&mut self, old: &Path, new: &FileData) {
        if let Some(f) = self.files.iter_mut().find(|f| f.path == old) {
            *f = new.clone();
            if old != new.path {
                for p in self.playlists.iter_mut().flat_map(|p| &mut p.files).filter(|p| *p == old) {
                    *p = new.path.clone();
                }
            }
            self.touch();
        }
    }

    pub fn remove(&mut self, gone: &std::collections::HashSet<PathBuf>) {
        self.files.retain(|f| !gone.contains(&f.path));
        for p in &mut self.playlists {
            p.files.retain(|f| !gone.contains(f));
        }
        self.touch();
    }
}

pub fn is_unchanged(path: &Path, known: &HashMap<PathBuf, (u64, u64)>) -> bool {
    let Some(old) = known.get(path) else { return false };
    std::fs::metadata(path).is_ok_and(|m| (m.len(), m.modified().map_or(0, seconds)) == *old)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    ArtistYearAlbum,
    Genre,
    Decade,
    Album,
    Rating,
    Encoder,
    Folder,
}

impl View {
    pub const ALL: [View; 7] = [View::ArtistYearAlbum, View::Genre, View::Decade, View::Album, View::Rating, View::Encoder, View::Folder];

    pub fn name(self) -> &'static str {
        match self {
            View::ArtistYearAlbum => tr("Künstler – Jahr – Album", "Artist – year – album"),
            View::Genre => tr("Genre – Künstler", "Genre – artist"),
            View::Decade => tr("Jahrzehnt", "Decade"),
            View::Album => tr("Album", "Album"),
            View::Rating => tr("Wertung", "Rating"),
            View::Encoder => tr("Encoder", "Encoder"),
            View::Folder => tr("Ordner", "Folders"),
        }
    }

    /// The branches a file belongs to, from outside to inside.
    pub fn path(self, f: &FileData) -> Vec<String> {
        let v = |i: usize| {
            let s = f.values[i].trim();
            if s.is_empty() { tr("(ohne Angabe)", "(not set)").to_string() } else { s.to_string() }
        };
        let artist = || if f.values[fields::ALBUM_ARTIST].trim().is_empty() { v(fields::ARTIST) } else { v(fields::ALBUM_ARTIST) };
        match self {
            View::ArtistYearAlbum => vec![artist(), format!("{} – {}", v(fields::YEAR), v(fields::ALBUM))],
            View::Genre => vec![v(fields::GENRE), artist()],
            View::Decade => {
                let y: String = f.values[fields::YEAR].chars().take(4).collect();
                let decade = if y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()) { format!("{}0", &y[..3]) } else { v(fields::YEAR) };
                vec![decade, artist()]
            }
            View::Album => vec![v(fields::ALBUM)],
            View::Rating => vec![v(fields::RATING)],
            View::Encoder => vec![if f.audio.encoder.is_empty() { tr("(unbekannt)", "(unknown)").into() } else { f.audio.encoder.clone() }],
            View::Folder => vec![f.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_follows_changes() {
        let file = std::env::temp_dir().join(format!("consigliere-lib-{}.json", std::process::id()));
        let mut l = Library::default();
        let f = crate::vars::tests::sample();
        l.put(vec![f.clone(), f.clone()]);
        assert_eq!(l.files.len(), 1);
        l.playlists.push(Playlist { name: "Liste".into(), files: vec![f.path.clone()] });
        let mut moved = f.clone();
        moved.path = "/neu.mp3".into();
        l.follow(&f.path, &moved);
        l.save(&file).unwrap();
        let back = Library::load(&file).unwrap();
        assert_eq!(back.files[0].values, f.values);
        assert_eq!(back.playlists[0].files, [PathBuf::from("/neu.mp3")]);
        std::fs::write(&file, "kaputt").unwrap();
        assert!(Library::load(&file).is_err());
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn decades() {
        let mut f = crate::vars::tests::sample();
        f.values[fields::YEAR] = "1987-05-01".into();
        assert_eq!(View::Decade.path(&f)[0], "1980");
        f.values[fields::YEAR] = "ü987".into();
        assert_eq!(View::Decade.path(&f)[0], "ü987");
    }
}
