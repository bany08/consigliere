//! Short excerpts of songs, for example for a music quiz, with a list of what they are.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::convert::{self, Preset, Result, Tool};
use crate::fields;
use crate::i18n::tr;
use crate::tags::{self, Changes, WriteSettings};
use crate::text::{self, IllegalRules};

/// The list next to the excerpts. The name is the same in both languages, so that it is found again.
pub const LIST: &str = "Kartenliste.csv";


#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// For the online quiz: `id.mp3` without tags, `id.jpg` and two tables.
    pub online: bool,
    pub seconds: u32,
    /// Where an excerpt starts if the song has no place of its own.
    pub start: u32,
    pub fade: bool,
    /// Files are only numbered, so that their names give nothing away.
    pub hidden_names: bool,
    pub tags: bool,
    pub list: bool,
    pub folder: PathBuf,
    /// Name of the output format.
    pub preset: String,
}

impl Default for Options {
    fn default() -> Self {
        Options { online: false, seconds: 20, start: 30, fade: true, hidden_names: false, tags: true, list: true, folder: PathBuf::new(), preset: String::new() }
    }
}

/// Formats that can hold title, artist and so on. The online quiz takes only MP3.
pub fn usable(presets: &[Preset], online: bool) -> impl Iterator<Item = &Preset> {
    presets.iter().filter(move |p| if online { p.tool == Tool::Lame } else { p.tool != Tool::Wav })
}

/// The format of that name, otherwise the first usable one.
pub fn chosen<'a>(presets: &'a [Preset], o: &Options) -> Option<&'a Preset> {
    usable(presets, o.online).find(|p| p.name == o.preset).or(usable(presets, o.online).next())
}

/// What was chosen for one song. It is kept while other folders are looked at.
#[derive(Clone, Default)]
pub struct Mark {
    pub on: bool,
    /// Own start and length in seconds; without them the general ones count.
    pub start: Option<u32>,
    pub seconds: Option<u32>,
    /// The mark for the online quiz, by which a renamed file is found again.
    pub id: Option<String>,
    pub result: Option<Result<PathBuf>>,
}

impl Mark {
    pub fn has_times(&self) -> bool {
        self.start.is_some() || self.seconds.is_some()
    }

    /// The file behind this path carries the mark `id`. If it was another song before,
    /// its times do not count any more.
    pub fn is_song(&mut self, id: Option<String>) {
        if self.id.is_some() && id.is_some() && self.id != id {
            (self.start, self.seconds) = (None, None);
        }
        self.id = id.or(self.id.take());
    }
}

/// Start and length of one song as they are kept between two starts of the program.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Times {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
}

/// A file that cannot be read is reported, so that it is not replaced by an empty one.
pub fn load_times(path: &Path) -> Result<Vec<Times>> {
    match std::fs::read(path) {
        Ok(t) => serde_json::from_slice(&t).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn save_times(path: &Path, clips: &HashMap<PathBuf, Mark>) -> Result<()> {
    let mut list: Vec<Times> =
        clips.iter().filter(|(_, m)| m.has_times()).map(|(p, m)| Times { path: p.clone(), id: m.id.clone(), start: m.start, seconds: m.seconds }).collect();
    list.sort_by(|a, b| a.path.cmp(&b.path));
    let text = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
    crate::library::write_safely(path, &text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Start and length in seconds, moved forward if the song would end too early.
pub fn window(ms: u64, start: u32, seconds: u32) -> (f64, f64) {
    let (total, start, seconds) = (ms as f64 / 1000.0, start as f64, seconds as f64);
    if total <= 0.0 {
        return (start, seconds);
    }
    let len = seconds.min(total);
    (start.min(total - len), len)
}

/// The first four digits in a row: "1980-07-25" and "25.07.1980" both give 1980.
pub fn year(date: &str) -> Option<&str> {
    date.split(|c: char| !c.is_ascii_digit()).find(|p| p.len() == 4)
}

/// Guesses the film or series from an album such as "Pulp Fiction (Original Soundtrack)".
pub fn film_from(album: &str, genre: &str) -> Option<String> {
    const FILLER: &str = r"(?:the|an?|original|official|complete|tv|television|series|netflix|film|movie|score|music|from)";
    const KEY: &str = r"(?:motion picture|soundtrack|filmmusik|original score|film score|o\.s\.t|ost\b|music from|musik aus)";
    static LEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^(?:{FILLER}\s+)*{KEY}")).expect("fixed pattern"));
    static FILM: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)^(.+?)[\s(\[:,–-]+(?:{FILLER}\s+)*{KEY}")).expect("fixed pattern"));
    let album = album.trim();
    if album.is_empty() || LEADING.is_match(album) {
        return None;
    }
    if let Some(c) = FILM.captures(album) {
        return Some(c[1].trim().to_string());
    }
    genre.to_lowercase().contains("soundtrack").then(|| album.to_string())
}

/// File name without extension.
pub fn name(number: u32, artist: &str, title: &str, hidden: bool, illegal: &IllegalRules) -> String {
    let mut out = format!("{number:03}");
    if !hidden {
        for part in [artist, title].map(|p| text::clean_name(p, illegal)) {
            if !part.trim().is_empty() {
                out += &format!(" - {}", part.trim());
            }
        }
    }
    // File systems allow 255 bytes.
    while out.len() > 200 {
        out.pop();
    }
    out.trim_end().to_string()
}

pub struct Job<'a> {
    pub source: &'a Path,
    pub start: f64,
    pub len: f64,
    pub fade: bool,
    pub preset: &'a Preset,
    pub folder: &'a Path,
    pub name: &'a str,
    /// Takes the place of an earlier excerpt of this name.
    pub replace: bool,
    /// `None` leaves the new file without any details.
    pub tags: Option<&'a Changes>,
}

/// Writes one excerpt and returns its path. The song itself is only read.
pub fn make(j: &Job, ws: &WriteSettings) -> Result<PathBuf> {
    let id = format!(".consigliere-{}-clip", std::process::id());
    let wav = convert::Temp(j.folder.join(format!("{id}.wav")));
    let half = convert::Temp(j.folder.join(format!("{id}.{}", j.preset.tool.extension())));
    let mut c = convert::command("ffmpeg");
    c.args(["-v", "error", "-y", "-ss", &format!("{:.3}", j.start), "-t", &format!("{:.3}", j.len), "-i"]).arg(j.source);
    c.args(["-map", "0:a:0", "-map_metadata", "-1"]);
    if j.fade && j.len > 4.0 {
        c.args(["-af", &format!("afade=t=in:d=1,afade=t=out:st={:.3}:d=1", j.len - 1.0)]);
    }
    convert::run(c.args(["-f", "wav"]).arg(&wav.0))?;
    // A header alone means that the song ends before this place.
    if wav.0.metadata().map_err(|e| e.to_string())?.len() < 2000 {
        return Err(tr("An dieser Stelle ist kein Ton mehr.", "There is no sound at this place.").into());
    }
    convert::encode(j.preset, &wav.0, &half.0)?;
    if let Some(t) = j.tags {
        tags::write(&half.0, t, ws)?;
    }
    let extension = j.preset.tool.extension();
    let target = if j.replace { j.folder.join(format!("{}.{extension}", j.name)) } else { convert::free_name(j.folder, j.name, extension) };
    std::fs::rename(&half.0, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

// ------------------------------------------------------------ list of cards

fn heads() -> [Vec<String>; 2] {
    let film = &fields::FIELDS[fields::FILM];
    [
        ["Nr", "Dateiname", "Titel", "Künstler", "Jahr", film.de, "Genre"].map(str::to_string).to_vec(),
        ["No", "Filename", "Title", "Artist", "Year", film.en, "Genre"].map(str::to_string).to_vec(),
    ]
}

/// The lines of the list in this folder, if it is one of ours and still has its columns.
fn own_list(path: &Path) -> Option<Vec<Vec<String>>> {
    let text = String::from_utf8(std::fs::read(path).ok()?).ok()?;
    let mut rows = crate::lists::read_csv(&text, ';', '"');
    let head = if rows.is_empty() { return None } else { rows.remove(0) };
    let heads = heads();
    // The first lists had no genre yet.
    if heads.iter().any(|h| h[..6] == head[..]) {
        rows.iter_mut().for_each(|r| r.resize(7, String::new()));
    } else if !heads.contains(&head) {
        return None;
    }
    Some(rows)
}

/// The number after the highest one used in this folder, so that a second round goes on counting.
pub fn next_number(folder: &Path) -> u32 {
    let listed = own_list(&folder.join(LIST)).unwrap_or_default();
    let listed = listed.into_iter().filter_map(|r| r.first()?.parse::<u32>().ok());
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| tags::is_audio(&e.path())).filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let digits = name.find(|c: char| !c.is_ascii_digit())?;
        // Four digits are more likely a year at the start of a name.
        (digits == 3 && name[3..].starts_with(['.', ' '])).then(|| name[..3].parse().ok())?
    });
    listed.chain(files).max().unwrap_or(0) + 1
}

/// Adds lines to the list, or starts one. A foreign file of that name is left alone.
pub fn add_to_list(folder: &Path, rows: &[Vec<String>]) -> Result<PathBuf> {
    let path = folder.join(LIST);
    let head = &heads()[usize::from(tr("de", "en") == "en")];
    let (path, mut all) = match own_list(&path) {
        Some(old) => (path, old),
        None => (convert::free_name(folder, "Kartenliste", "csv"), Vec::new()),
    };
    all.extend_from_slice(rows);
    let text = format!("\u{feff}{}", crate::lists::csv(head, &all, ';', '"'));
    crate::library::write_safely(&path, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(path)
}

// ------------------------------------------------------------ listening

/// Plays a part of a song without a window. Dropping it stops the sound.
pub struct Player {
    pub path: PathBuf,
    child: Child,
}

impl Player {
    pub fn start(path: &Path, start: f64, len: f64) -> Result<Player> {
        let child = convert::command("ffplay")
            .args(["-v", "quiet", "-nodisp", "-autoexit", "-vn", "-ss", &format!("{start:.3}"), "-t", &format!("{len:.3}"), "-i"])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(Player { path: path.to_path_buf(), child })
    }

    pub fn finished(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_stays_inside_the_song() {
        assert_eq!(window(200_000, 30, 60), (30.0, 60.0));
        assert_eq!(window(80_000, 30, 60), (20.0, 60.0));
        assert_eq!(window(40_000, 30, 60), (0.0, 40.0));
        assert_eq!(window(0, 30, 60), (30.0, 60.0));
    }

    #[test]
    fn years_and_films() {
        assert_eq!(year("1980-07-25"), Some("1980"));
        assert_eq!(year("25.07.1980"), Some("1980"));
        assert_eq!(year("80"), None);
        for (album, film) in [
            ("Pulp Fiction (Music From The Motion Picture)", "Pulp Fiction"),
            ("Dirty Dancing (Original Motion Picture Soundtrack)", "Dirty Dancing"),
            ("Star Wars: Episode IV Original Soundtrack", "Star Wars: Episode IV"),
            ("Titanic - Musik aus dem Film", "Titanic"),
            ("Die fabelhafte Welt der Amélie [Filmmusik]", "Die fabelhafte Welt der Amélie"),
            ("Twin Peaks OST", "Twin Peaks"),
        ] {
            assert_eq!(film_from(album, "").as_deref(), Some(film));
        }
        for album in ["The Lost Boys", "Music From Big Pink", "The Original Soundtrack", "Almost There", "Ghost Stories", ""] {
            assert_eq!(film_from(album, "Rock"), None, "{album}");
        }
        assert_eq!(film_from("Grease", "Soundtrack").as_deref(), Some("Grease"));
    }

    #[test]
    fn names() {
        let i = IllegalRules::default();
        assert_eq!(name(7, "AC/DC", "Hells Bells", false, &i), "007 - ACDC - Hells Bells");
        assert_eq!(name(7, "AC/DC", "Hells Bells", true, &i), "007");
        assert_eq!(name(12, "", "Lied", false, &i), "012 - Lied");
        assert!(name(1, &"ä".repeat(300), "x", false, &i).len() <= 200);
    }

    #[test]
    fn list_grows_and_foreign_files_stay() {
        let dir = std::env::temp_dir().join(format!("consigliere-cards-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let row = |n: &str| [n, "a.mp3", "Titel; mit Zeichen", "Ä", "1999", "", "Pop"].map(str::to_string).to_vec();
        assert_eq!(next_number(&dir), 1);
        add_to_list(&dir, &[row("001"), row("002")]).unwrap();
        assert_eq!(next_number(&dir), 3);
        let p = add_to_list(&dir, &[row("003")]).unwrap();
        let all = crate::lists::read_csv(&std::fs::read_to_string(&p).unwrap(), ';', '"');
        assert_eq!((all.len(), &all[3]), (4, &row("003")));
        std::fs::write(dir.join("010 - x.mp3"), "").unwrap();
        std::fs::write(dir.join("1999 - x.mp3"), "").unwrap();
        assert_eq!(next_number(&dir), 11);

        // A list from before there was a genre gets the new column.
        std::fs::write(dir.join(LIST), "\u{feff}Nr;Dateiname;Titel;Künstler;Jahr;Film/Serie\r\n004;b.mp3;T;K;1980;\r\n").unwrap();
        let all = crate::lists::read_csv(&std::fs::read_to_string(add_to_list(&dir, &[row("005")]).unwrap()).unwrap(), ';', '"');
        assert_eq!((all[0][6].as_str(), all[1].join("|").as_str(), &all[2]), ("Genre", "004|b.mp3|T|K|1980||", &row("005")));

        std::fs::write(dir.join(LIST), "etwas anderes").unwrap();
        assert!(add_to_list(&dir, &[row("001")]).unwrap().ends_with("Kartenliste (2).csv"));
        assert_eq!(std::fs::read_to_string(dir.join(LIST)).unwrap(), "etwas anderes");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
