//! Placeholders such as `%A%` or `%?AA;A%` in names, templates and filters.

use std::path::Path;

use crate::fields::{self, FIELDS};
use crate::i18n::tr;
use crate::tags::FileData;
use crate::text::{self, CaseRules, IllegalRules, PadRules, SplitRules};

/// Everything a placeholder can ask for.
pub struct Source<'a> {
    pub data: &'a FileData,
    /// Values on screen; they may differ from those in the file.
    pub values: &'a [String],
    pub user: &'a [(String, String)],
    pub counter: &'a str,
    pub split: &'a SplitRules,
    pub case: &'a CaseRules,
}

/// How values are prepared when they become part of a file name.
pub struct ForName<'a> {
    pub illegal: &'a IllegalRules,
    pub pad: &'a PadRules,
}

pub fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn folder_name(path: Option<&Path>) -> String {
    path.and_then(Path::file_name).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn expand(format: &str, src: &Source, name: Option<&ForName>) -> String {
    let mut out = String::new();
    let mut rest = format;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        let found = after.find('%').and_then(|b| Some((value(&after[..b], src, name)?, b)));
        match found {
            Some((v, b)) => {
                out.push_str(&match name {
                    Some(n) => text::clean_name(&v, n.illegal),
                    None => v,
                });
                rest = &after[b + 1..];
            }
            None => {
                // A lone percent sign or an unknown code stays readable.
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn value(code: &str, src: &Source, name: Option<&ForName>) -> Option<String> {
    let first = code.chars().next()?;
    let rest = &code[first.len_utf8()..];
    match first {
        '#' if rest.is_empty() => return Some(src.counter.to_string()),
        '#' => {
            let mut p = rest.splitn(3, '|');
            let v = value(p.next()?, src, name)?;
            let n: usize = p.next()?.trim().parse().ok()?;
            let parts = text::split_by_mask(&v, p.next()?).unwrap_or_default();
            return Some(n.checked_sub(1).and_then(|n| parts.get(n)).cloned().unwrap_or_default());
        }
        '?' => {
            let mut known = false;
            for c in rest.split(';') {
                if let Some(v) = value(c.trim(), src, name) {
                    known = true;
                    if !v.trim().is_empty() {
                        return Some(v);
                    }
                }
            }
            return known.then(String::new);
        }
        '*' => {
            let mut p = rest.rsplitn(3, ',');
            let len: usize = p.next()?.trim().parse().ok()?;
            let start: i64 = p.next()?.trim().parse().ok()?;
            return Some(part(&value(p.next()?, src, name)?, start, len));
        }
        '!' => {
            let case = text::Case::from_letter(rest.chars().next()?)?;
            return Some(text::change_case(&value(&rest[1..], src, name)?, case, src.case));
        }
        '$' => {
            return Some(src.user.iter().find(|(k, _)| k.eq_ignore_ascii_case(rest)).map(|(_, v)| v.clone()).unwrap_or_default());
        }
        _ => {}
    }
    let code = code.to_uppercase();
    if let Some(i) = fields::by_code(&code) {
        let v = src.values[i].clone();
        return Some(match name {
            Some(n) if i == fields::TRACK || i == fields::DISC => text::pad_number(&v, n.pad),
            _ => v,
        });
    }
    technical(&code, src)
}

/// Copies from `start` (counted from 1); a start of 0 or less counts from the end.
fn part(s: &str, start: i64, len: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    let take = |from: usize, len: usize| c.iter().skip(from).take(if len == 0 { usize::MAX } else { len }).collect();
    if start > 0 {
        return take(start as usize - 1, len);
    }
    let back = start.unsigned_abs() as usize;
    if len == 0 {
        take(c.len().saturating_sub(back), 0)
    } else {
        take(c.len().saturating_sub(back + len), len.min(c.len().saturating_sub(back)).max(1))
    }
}

fn technical(code: &str, src: &Source) -> Option<String> {
    let d = src.data;
    let path = &d.path;
    let folder = path.parent();
    let numbered = |prefix: char, max: usize| {
        let n: usize = code.strip_prefix(prefix)?.parse().ok()?;
        (1..=max).contains(&n).then_some(n - 1)
    };
    if let Some(n) = numbered('F', 9) {
        return Some(text::split(&stem(path), src.split).get(n).cloned().unwrap_or_default());
    }
    if let Some(n) = numbered('D', 5) {
        return Some(text::split(&folder_name(folder), src.split).get(n).cloned().unwrap_or_default());
    }
    if let Some(n) = numbered('U', 5) {
        return Some(folder_name(folder.and_then(|f| f.ancestors().nth(n + 1))));
    }
    if let Some(n) = code.strip_prefix("TE").and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=6).contains(n)) {
        return Some(if !d.kind.can_hold(n - 1) { "2" } else if d.tags[n - 1] { "1" } else { "0" }.into());
    }
    Some(match code {
        "AR" => {
            let album_artist = &src.values[fields::ALBUM_ARTIST];
            if album_artist.trim().is_empty() { src.values[fields::ARTIST].clone() } else { album_artist.clone() }
        }
        "F" => stem(path),
        "FF" => path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        "FP" => folder.map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        "D" => folder_name(folder),
        "B" => d.audio.bitrate.to_string(),
        "M" => d.audio.mode.clone(),
        "I" => d.audio.encoder.clone(),
        "ER" => d.audio.samplerate.to_string(),
        "V" => if d.audio.vbr { "VBR" } else { "" }.into(),
        "H" => text::duration(d.audio.ms),
        "S1" => text::date_time(d.modified).0,
        "S2" => text::date_time(d.modified).1,
        "Z" => crate::tags::extension(path),
        "FS" => text::thousands(d.size),
        "TS" => text::thousands(d.tag_size),
        "PT" => d.pictures.to_string(),
        "LR" => u8::from(!src.values[fields::LYRICS].is_empty()).to_string(),
        "UF" => src.user.len().to_string(),
        _ => return None,
    })
}

/// All placeholders with their meaning, for the help window and the insert menus.
pub fn list() -> Vec<(String, &'static str)> {
    let mut v: Vec<(String, &'static str)> = FIELDS.iter().map(|f| (format!("%{}%", f.code), f.name())).collect();
    for (code, de, en) in [
        ("%AR%", "Albumkünstler, sonst Künstler", "Album artist, otherwise artist"),
        ("%$Name%", "Eigenes Feld", "User field"),
        ("%F%", "Dateiname ohne Endung", "Filename without extension"),
        ("%FF%", "Dateiname mit Endung", "Filename with extension"),
        ("%FP%", "Ordnerpfad", "Folder path"),
        ("%F1%", "Teil 1 des Dateinamens (bis F9)", "Part 1 of the filename (up to F9)"),
        ("%D%", "Ordnername", "Folder name"),
        ("%D1%", "Teil 1 des Ordnernamens (bis D5)", "Part 1 of the folder name (up to D5)"),
        ("%U1%", "Übergeordneter Ordner (bis U5)", "Parent folder (up to U5)"),
        ("%#%", "Zähler", "Counter"),
        ("%B%", "Bitrate", "Bitrate"),
        ("%V%", "VBR oder leer", "VBR or empty"),
        ("%ER%", "Abtastrate", "Sample rate"),
        ("%M%", "Kanäle", "Channel mode"),
        ("%I%", "Encoder", "Encoder"),
        ("%H%", "Dauer", "Duration"),
        ("%S1%", "Dateidatum", "File date"),
        ("%S2%", "Dateiuhrzeit", "File time"),
        ("%Z%", "Dateityp", "File type"),
        ("%FS%", "Dateigröße", "File size"),
        ("%TS%", "Größe der Tags", "Tag size"),
        ("%PT%", "Anzahl Bilder", "Number of pictures"),
        ("%LR%", "Liedtext vorhanden (1/0)", "Has lyrics (1/0)"),
        ("%UF%", "Anzahl eigener Felder", "Number of user fields"),
        ("%TE1%", "ID3v1 vorhanden (1/0, 2 = passt nicht)", "Has ID3v1 (1/0, 2 = not applicable)"),
        ("%TE2%", "Lyrics3 vorhanden", "Has Lyrics3"),
        ("%TE3%", "ID3v2 vorhanden", "Has ID3v2"),
        ("%TE4%", "Vorbis-Tag vorhanden", "Has Vorbis comments"),
        ("%TE5%", "APE-Tag vorhanden", "Has APE tag"),
        ("%TE6%", "MP4-Tag vorhanden", "Has MP4 tag"),
        ("%?AA;A%", "Erster nicht leerer Wert", "First value that is not empty"),
        ("%#T|2|# - #%", "2. Teil des Titels nach Maske", "2nd part of the title by mask"),
        ("%*A,1,1%", "1 Zeichen des Künstlers ab Stelle 1", "1 character of the artist from position 1"),
        ("%!uA%", "Künstler groß (l klein, p Wortanfänge, f erster, s Satz)", "Artist in upper case (l lower, p proper, f first, s sentence)"),
    ] {
        v.push((code.to_string(), tr(de, en)));
    }
    v
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::tags::{Audio, Kind};

    pub fn sample() -> FileData {
        let mut values = vec![String::new(); fields::count()];
        values[fields::ARTIST] = "AC/DC".into();
        values[fields::TITLE] = "Hells Bells".into();
        values[fields::TRACK] = "1/10".into();
        FileData {
            path: "/musik/Rock/AC-DC/1980 - Back In Black/AC-DC - Hells Bells.mp3".into(),
            kind: Kind::Mpeg,
            values,
            user: vec![("Regal".into(), "B3".into())],
            pictures: 1,
            tags: [true, false, true, false, false, false],
            audio: Audio { bitrate: 192, vbr: true, samplerate: 44100, mode: "Stereo".into(), encoder: "LAME".into(), ms: 312_000 },
            size: 7_500_000,
            tag_size: 2048,
            modified: std::time::UNIX_EPOCH,
        }
    }

    fn run(f: &str, name: bool) -> String {
        let d = sample();
        let (split, case) = (SplitRules::default(), CaseRules::default());
        let src = Source { data: &d, values: &d.values, user: &d.user, counter: "07", split: &split, case: &case };
        let (illegal, pad) = (IllegalRules::default(), PadRules::default());
        expand(f, &src, name.then_some(&ForName { illegal: &illegal, pad: &pad }))
    }

    #[test]
    fn plain_codes() {
        assert_eq!(run("%A% / %T% %H% %V% %FS%", false), "AC/DC / Hells Bells 05:12 VBR 7.500.000");
        assert_eq!(run("%F1%|%F2%|%D1%|%D2%|%U1%|%U2%", false), "AC-DC|Hells Bells|1980|Back In Black|AC-DC|Rock");
        assert_eq!(run("%TE1%%TE2%%TE3%%TE4%", false), "1012");
        assert_eq!(run("%$regal% %#%", false), "B3 07");
    }

    #[test]
    fn names_are_cleaned_and_padded() {
        assert_eq!(run("%A%/%R%.%T%", true), "ACDC/01.Hells Bells");
        assert_eq!(run("%T%", true), "Hells Bells");
    }

    #[test]
    fn special_forms() {
        assert_eq!(run("%?AA;A%", false), "AC/DC");
        assert_eq!(run("%AR%", false), "AC/DC");
        assert_eq!(run("%*T,1,1%", false), "H");
        assert_eq!(run("%*T,7,0%", false), "Bells");
        assert_eq!(run("%*T,-5,0%", false), "Bells");
        assert_eq!(run("%!uT%", false), "HELLS BELLS");
        assert_eq!(run("%!u*T,1,3%", false), "HEL");
        assert_eq!(run("%#F|2|# - #%", false), "Hells Bells");
        assert_eq!(run("100% %T% %nix%", false), "100% Hells Bells %nix%");
    }
}
