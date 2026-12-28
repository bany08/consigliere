//! What the online quiz needs: a mark for every song, own facts about it, and two tables.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::files::Result;
use crate::i18n::tr;
use crate::lists::read_csv;
use crate::tags::{self, Changes, FileData, WriteSettings};

pub const SONGS: &str = "songs.csv";
pub const FACTS: &str = "infos.csv";
const SONG_HEAD: &str = "id;interpret;titel;jahr;kategorien;quelle;film";
/// Tables up to version 0.7.0 end before this column. They get it with the next export.
const NEW_COLUMN: &str = ";film";
const FACT_HEAD: &str = "id;info;quelle";

/// All own fields of the quiz start like this. Excerpts never carry them.
const PREFIX: &str = "QUIZ_";
const ID: &str = "QUIZ_ID";
const FACT: &str = "QUIZ_INFO_";
const SOURCE: &str = "_QUELLE";

/// Largest cover in pixels.
pub const COVER: u32 = 600;
/// What the columns of the database hold, in characters.
const LONGEST_NAME: usize = 200;
pub const LONGEST_FACT: usize = 1000;
const LONGEST_SOURCE: usize = 500;

pub type User = [(String, String)];

pub fn is_own(key: &str) -> bool {
    key.get(..PREFIX.len()).is_some_and(|k| k.eq_ignore_ascii_case(PREFIX))
}

fn value<'a>(user: &'a User, key: &str) -> Option<&'a str> {
    user.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ------------------------------------------------------------ mark

/// 16 characters from 0-9 and a-f by chance, a letter first.
pub fn new_id() -> Result<String> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{}{}", (b'a' + (b[0] >> 4) % 6) as char, &hex[1..]))
}

fn is_id(s: &str) -> bool {
    s.len() == 16 && s.starts_with(|c| matches!(c, 'a'..='f')) && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// The mark in a file, if there is one.
pub fn id_of(user: &User) -> Result<Option<String>> {
    match value(user, ID) {
        None => Ok(None),
        Some(id) if is_id(id) => Ok(Some(id.to_string())),
        Some(id) => Err(format!("{}: {id}", tr("Die Kennung im Feld QUIZ_ID ist ungültig", "The mark in the field QUIZ_ID is not valid"))),
    }
}

/// Gives a song its mark and returns the file as it is now. This step cannot be taken back,
/// because a mark that was given out must not change.
pub fn give_id(song: &Path, ws: &WriteSettings) -> Result<(String, FileData)> {
    let id = new_id()?;
    let ws = WriteSettings { undo: None, ..ws.clone() };
    tags::write(song, &Changes { user: vec![(ID.into(), id.clone())], ..Default::default() }, &ws)?;
    let data = tags::read(song)?;
    if id_of(&data.user)?.as_ref() != Some(&id) {
        return Err(tr("Die Kennung ließ sich nicht in der Datei speichern.", "The mark could not be saved in the file.").into());
    }
    Ok((id, data))
}

/// For every song the other one that carries the same mark, if any.
pub fn twins(ids: &[Option<String>]) -> Vec<Option<usize>> {
    let mut first: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, id) in ids.iter().enumerate() {
        if let Some(id) = id {
            first.entry(id).or_default().push(i);
        }
    }
    ids.iter().enumerate().map(|(i, id)| first.get(id.as_deref()?)?.iter().copied().find(|&o| o != i)).collect()
}

// ------------------------------------------------------------ own facts

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fact {
    pub text: String,
    /// Address of a page, or empty.
    pub source: String,
}

impl Fact {
    /// What is wrong with it, if anything.
    pub fn problem(&self) -> Option<&'static str> {
        let (text, source) = (one_line(&self.text), self.source.trim());
        if text.chars().count() > LONGEST_FACT {
            return Some(tr("Eine Info darf höchstens 1000 Zeichen haben.", "A fact may have up to 1000 characters."));
        }
        if source.is_empty() {
            return None;
        }
        if !(source.starts_with("http://") || source.starts_with("https://")) || source.contains(char::is_whitespace) {
            return Some(tr("Die Quelle muss ein Link mit http:// oder https:// sein, oder leer.", "The source must be a link with http:// or https://, or empty."));
        }
        (source.chars().count() > LONGEST_SOURCE).then(|| tr("Der Link darf höchstens 500 Zeichen haben.", "The link may have up to 500 characters."))
    }
}

/// The facts kept in the own fields of a song, in their order.
pub fn facts(user: &User) -> Vec<Fact> {
    let mut found: Vec<(u32, Fact)> = user
        .iter()
        .filter_map(|(k, v)| {
            let n = k.to_uppercase().strip_prefix(FACT)?.parse().ok()?;
            let source = value(user, &format!("{FACT}{n}{SOURCE}")).unwrap_or_default().to_string();
            Some((n, Fact { text: v.clone(), source }))
        })
        .collect();
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1).filter(|f| !f.text.trim().is_empty()).collect()
}

/// Puts these facts in place of the ones in the fields. Those without text are left out.
pub fn set_facts(user: &mut Vec<(String, String)>, facts: &[Fact]) {
    user.retain(|(k, _)| !k.to_uppercase().starts_with(FACT));
    for (n, f) in facts.iter().filter(|f| !f.text.trim().is_empty()).enumerate() {
        user.push((format!("{FACT}{}", n + 1), one_line(&f.text)));
        if !f.source.trim().is_empty() {
            user.push((format!("{FACT}{}{SOURCE}", n + 1), f.source.trim().to_string()));
        }
    }
}

// ------------------------------------------------------------ tables

/// One line for the songs, if everything the quiz needs is there. `categories` are divided by semicolons.
pub fn song_row(id: &str, artist: &str, title: &str, year: &str, categories: &str, film: &str, song: &Path) -> Result<Vec<String>> {
    let (artist, title) = (one_line(artist), one_line(title));
    if artist.is_empty() || title.is_empty() || year.is_empty() {
        return Err(tr("Für das Online-Quiz fehlt Titel, Künstler oder Jahr.", "The online quiz needs a title, an artist and a year.").into());
    }
    if [&artist, &title].iter().any(|t| t.chars().count() > LONGEST_NAME) {
        return Err(tr("Titel oder Künstler ist länger als 200 Zeichen.", "Title or artist is longer than 200 characters.").into());
    }
    let categories = categories.split([';', ',']).map(one_line).filter(|c| !c.is_empty()).collect::<Vec<_>>().join(",");
    Ok(vec![id.into(), artist, title, year.into(), categories, file_name(song), one_line(film)])
}

pub fn fact_rows(id: &str, user: &User) -> Result<Vec<Vec<String>>> {
    facts(user)
        .into_iter()
        .map(|f| match f.problem() {
            Some(p) => Err(p.to_string()),
            None => Ok(vec![id.to_string(), one_line(&f.text), f.source.trim().to_string()]),
        })
        .collect()
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The lines of a table in this folder, if it is one of ours.
fn own_table(path: &Path, head: &str) -> Option<Vec<Vec<String>>> {
    let text = String::from_utf8(std::fs::read(path).ok()?).ok()?;
    let mut rows = read_csv(&text, ';', '"');
    let found = rows.first()?.join(";");
    let ours = found == head || head.strip_suffix(NEW_COLUMN) == Some(&found);
    let (there, wanted) = (found.split(';').count(), head.split(';').count());
    let filled = |mut r: Vec<String>| {
        r.resize(wanted, String::new());
        r
    };
    ours.then(|| rows.split_off(1).into_iter().filter(|r| r.len() == there).map(filled).collect())
}

/// Where a table is written: its own place, unless a foreign file is there.
fn place(folder: &Path, name: &str, head: &str) -> (PathBuf, Vec<Vec<String>>) {
    let path = folder.join(name);
    match own_table(&path, head) {
        Some(rows) => (path, rows),
        None => (crate::convert::free_name(folder, name.trim_end_matches(".csv"), "csv"), Vec::new()),
    }
}

/// UTF-8 without a byte order mark, which would become part of the first column name.
fn save(path: &Path, head: &str, rows: &[Vec<String>]) -> Result<()> {
    let mut text = format!("{head}\r\n");
    for r in rows {
        text += &r.iter().map(|c| format!("\"{}\"", c.replace('"', "\"\""))).collect::<Vec<_>>().join(";");
        text += "\r\n";
    }
    crate::library::write_safely(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The songs that are in the table already, by mark.
pub fn listed(folder: &Path) -> HashMap<String, Vec<String>> {
    own_table(&folder.join(SONGS), SONG_HEAD).unwrap_or_default().into_iter().map(|r| (r[0].clone(), r)).collect()
}

/// Whether a line of the table is about another song than `new`, although both have the same mark:
/// another file, and neither artist nor title agree.
pub fn is_other_song(old: &[String], new: &[String]) -> bool {
    let differs = |i: usize| old[i].to_lowercase() != new[i].to_lowercase();
    differs(5) && differs(1) && differs(2)
}

/// Puts songs and their facts into both tables. Songs that are there already get new lines.
/// If facts would be lost, `keep` gets the old table first. Returns the names of the tables.
pub fn save_tables(folder: &Path, songs: &[Vec<String>], facts: &[Vec<String>], keep: impl Fn(&Path) -> Result<()>) -> Result<String> {
    let (song_path, mut all) = place(folder, SONGS, SONG_HEAD);
    for new in songs {
        match all.iter_mut().find(|r| r[0] == new[0]) {
            Some(r) => {
                // Categories may have been added by hand.
                let by_hand = std::mem::take(&mut r[4]);
                r.clone_from(new);
                if r[4].is_empty() {
                    r[4] = by_hand;
                }
            }
            None => all.push(new.clone()),
        }
    }
    save(&song_path, SONG_HEAD, &all)?;

    let (fact_path, old) = place(folder, FACTS, FACT_HEAD);
    let renewed = |r: &Vec<String>| songs.iter().any(|s| s[0] == r[0]);
    if old.iter().any(|r| renewed(r) && !facts.contains(r)) {
        keep(&fact_path)?;
    }
    let all: Vec<_> = old.into_iter().filter(|r| !renewed(r)).chain(facts.iter().cloned()).collect();
    save(&fact_path, FACT_HEAD, &all)?;
    Ok(format!("{}, {}", file_name(&song_path), file_name(&fact_path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks() {
        let ids: Vec<String> = (0..500).map(|_| new_id().unwrap()).collect();
        assert!(ids.iter().all(|i| is_id(i)));
        assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), 500);
        for bad in ["", "1234567890abcdef", "A234567890abcdef", "a234567890abcde", "a234567890abcdeg"] {
            assert!(!is_id(bad), "{bad}");
        }
        let user = |v: &str| vec![("quiz_id".to_string(), v.to_string())];
        assert_eq!(id_of(&user("a234567890abcdef")), Ok(Some("a234567890abcdef".into())));
        assert_eq!(id_of(&[]), Ok(None));
        assert!(id_of(&user("kaputt")).is_err());
        let some = |s: &str| Some(s.to_string());
        assert_eq!(twins(&[some("a"), None, some("b"), some("a"), None]), [Some(3), None, None, Some(0), None]);
    }

    #[test]
    fn facts_are_kept_in_fields() {
        let fact = |t: &str, s: &str| Fact { text: t.into(), source: s.into() };
        let mut user = vec![("QUIZ_ID".to_string(), "a".to_string()), ("MOOD".into(), "x".into())];
        set_facts(&mut user, &[fact("Erste\nInfo", " https://x.de/a "), fact("  ", "https://leer"), fact("Zweite", "")]);
        assert_eq!(facts(&user), [fact("Erste Info", "https://x.de/a"), fact("Zweite", "")]);
        assert_eq!(user.len(), 5);
        set_facts(&mut user, &[fact("Zweite", "")]);
        assert_eq!((facts(&user), user.len()), (vec![fact("Zweite", "")], 3));
        assert!(is_own("quiz_info_1") && !is_own("QUIZ") && !is_own("MOOD"));

        assert_eq!(fact(&"ä".repeat(1000), "http://x").problem(), None);
        for f in [fact(&"ä".repeat(1001), ""), fact("a", "www.x.de"), fact("a", "https://x y"), fact("a", &format!("https://{}", "x".repeat(493)))] {
            assert!(f.problem().is_some());
        }
        set_facts(&mut user, &[fact("a", "ftp://x")]);
        assert!(fact_rows("a1", &user).is_err());
    }

    #[test]
    fn tables() {
        let dir = std::env::temp_dir().join(format!("consigliere-quiz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = |id: &str, title: &str, genre: &str| song_row(id, "Ä; \"B\"", title, "1982", genre, if id == "a1" { "Film;\n \"X\"" } else { "" }, Path::new("/x/Lied 1.flac")).unwrap();
        let fact = |id: &str, t: &str| vec![id.to_string(), t.to_string(), String::new()];
        let kept = std::cell::Cell::new(0);
        let keep = |_: &Path| {
            kept.set(kept.get() + 1);
            Ok(())
        };
        save_tables(&dir, &[song("a1", "Eins", "Rock; Pop"), song("b2", "Zwei", "")], &[fact("a1", "Alt"), fact("b2", "Bleibt")], keep).unwrap();
        assert_eq!(kept.get(), 0);
        let names = save_tables(&dir, &[song("a1", "Eins\nneu", ""), song("c3", "Drei", "")], &[fact("a1", "Neu")], keep).unwrap();
        assert_eq!((names.as_str(), kept.get()), ("songs.csv, infos.csv", 1));
        let text = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap();
        let start = "\"Ä; \"\"B\"\"\"";
        assert_eq!(
            text(SONGS),
            format!("{SONG_HEAD}\r\n\"a1\";{start};\"Eins neu\";\"1982\";\"Rock,Pop\";\"Lied 1.flac\";\"Film; \"\"X\"\"\"\r\n\"b2\";{start};\"Zwei\";\"1982\";\"\";\"Lied 1.flac\";\"\"\r\n\"c3\";{start};\"Drei\";\"1982\";\"\";\"Lied 1.flac\";\"\"\r\n")
        );
        assert_eq!(text(FACTS), format!("{FACT_HEAD}\r\n\"b2\";\"Bleibt\";\"\"\r\n\"a1\";\"Neu\";\"\"\r\n"));
        assert_eq!(listed(&dir)["a1"][2], "Eins neu");
        for (artist, title, year) in [("", "T", "1982"), ("A", " ", "1982"), ("A", "T", ""), ("A", &"x".repeat(201), "1982")] {
            assert!(song_row("a1", artist, title, year, "", "", Path::new("x")).is_err());
        }
        let row = |a: &str, t: &str, f: &str| song_row("a1", a, t, "1982", "", "", Path::new(f)).unwrap();
        assert!(is_other_song(&row("A", "T", "1.mp3"), &row("B", "U", "2.mp3")));
        assert!(!is_other_song(&row("A", "T", "1.mp3"), &row("a", "U", "2.mp3")) && !is_other_song(&row("A", "T", "1.mp3"), &row("B", "U", "1.mp3")));
        // A table from before the film was exported goes on, with its songs and categories.
        std::fs::write(dir.join(SONGS), "id;interpret;titel;jahr;kategorien;quelle\r\n\"a1\";\"A\";\"Eins\";\"1982\";\"Von Hand\";\"1.mp3\"\r\n\"b2\";\"B\";\"Zwei\";\"1983\";\"Pop\";\"2.mp3\"\r\n").unwrap();
        assert_eq!(listed(&dir)["b2"].len(), 7);
        assert_eq!(save_tables(&dir, &[song("a1", "Eins", "")], &[], keep).unwrap(), "songs.csv, infos.csv");
        assert_eq!(text(SONGS), format!("{SONG_HEAD}\r\n\"a1\";{start};\"Eins\";\"1982\";\"Von Hand\";\"Lied 1.flac\";\"Film; \"\"X\"\"\"\r\n\"b2\";\"B\";\"Zwei\";\"1983\";\"Pop\";\"2.mp3\";\"\"\r\n"));
        // A foreign file stays.
        std::fs::write(dir.join(SONGS), "etwas anderes").unwrap();
        assert_eq!(save_tables(&dir, &[song("a1", "Eins", "")], &[], keep).unwrap(), "songs (2).csv, infos.csv");
        assert_eq!(text(SONGS), "etwas anderes");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
