//! Playlists and tables: M3U, PLS, HTML and CSV.

use std::path::{Path, PathBuf};

use crate::i18n::tr;

pub type Result<T> = std::result::Result<T, String>;

pub struct Entry {
    pub path: PathBuf,
    pub seconds: u64,
    pub label: String,
}

/// Path as seen from the playlist's folder, if the file lies below it.
fn relative(path: &Path, base: Option<&Path>) -> String {
    base.and_then(|b| path.strip_prefix(b).ok()).unwrap_or(path).to_string_lossy().into_owned()
}

pub fn m3u(list: &[Entry], base: Option<&Path>, extended: bool) -> String {
    let mut out = String::from(if extended { "#EXTM3U\n" } else { "" });
    for e in list {
        if extended {
            out += &format!("#EXTINF:{},{}\n", e.seconds, e.label.replace('\n', " "));
        }
        out += &relative(&e.path, base);
        out.push('\n');
    }
    out
}

pub fn pls(list: &[Entry], base: Option<&Path>) -> String {
    let mut out = String::from("[playlist]\n");
    for (i, e) in list.iter().enumerate() {
        let n = i + 1;
        out += &format!("File{n}={}\nTitle{n}={}\nLength{n}={}\n", relative(&e.path, base), e.label.replace('\n', " "), e.seconds);
    }
    out + &format!("NumberOfEntries={}\nVersion=2\n", list.len())
}

/// Files named in an M3U or PLS list; relative entries start at the list's folder.
pub fn read_playlist(path: &Path) -> Result<Vec<PathBuf>> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        // Older lists use one byte per character.
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    };
    let is_pls = crate::tags::extension(path) == "pls";
    let base = path.parent().unwrap_or(Path::new(""));
    Ok(text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter_map(|l| {
            if is_pls {
                let (key, value) = l.split_once('=')?;
                return key.to_lowercase().starts_with("file").then_some(value);
            }
            (!l.is_empty() && !l.starts_with('#')).then_some(l)
        })
        .filter(|l| !l.contains("://"))
        .map(|l| base.join(if cfg!(windows) { l.to_string() } else { l.replace('\\', "/") }))
        .collect())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn html(title: &str, head: &[String], rows: &[Vec<String>]) -> String {
    let cells = |tag: &str, r: &[String]| r.iter().map(|c| format!("<{tag}>{}</{tag}>", escape(c))).collect::<String>();
    let body: String = rows.iter().map(|r| format!("<tr>{}</tr>\n", cells("td", r))).collect();
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>{t}</title><style>\n\
         body{{font:14px sans-serif;margin:24px}}table{{border-collapse:collapse}}\n\
         th,td{{border:1px solid #bbb;padding:3px 8px;text-align:left}}th{{background:#e8ece3}}\n\
         tr:nth-child(even){{background:#f5f7f2}}\n</style></head><body>\n<h1>{t}</h1>\n<p>{n} {f}</p>\n\
         <table>\n<tr>{h}</tr>\n{body}</table>\n</body></html>\n",
        t = escape(title),
        n = rows.len(),
        f = tr("Dateien", "files"),
        h = cells("th", head),
    )
}

pub fn csv(head: &[String], rows: &[Vec<String>], delimiter: char, quote: char) -> String {
    let cell = |c: &String| {
        if c.contains([delimiter, quote, '\n', '\r']) {
            format!("{quote}{}{quote}", c.replace(quote, &format!("{quote}{quote}")))
        } else {
            c.clone()
        }
    };
    let line = |r: &[String]| r.iter().map(cell).collect::<Vec<_>>().join(&delimiter.to_string()) + "\r\n";
    std::iter::once(line(head)).chain(rows.iter().map(|r| line(r))).collect()
}

pub fn read_csv(text: &str, delimiter: char, quote: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c != quote {
                cell.push(c);
            } else if chars.peek() == Some(&quote) {
                cell.push(quote);
                chars.next();
            } else {
                quoted = false;
            }
        } else if c == quote && cell.is_empty() {
            quoted = true;
        } else if c == delimiter {
            row.push(std::mem::take(&mut cell));
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else if c != '\r' {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_round_trip() {
        let head = vec!["Titel".to_string(), "Text".to_string()];
        let rows = vec![vec!["a;b".to_string(), "sagt \"ja\"\nund geht".to_string()], vec!["ä".into(), String::new()]];
        let mut want = vec![head.clone()];
        want.extend(rows.clone());
        assert_eq!(read_csv(&csv(&head, &rows, ';', '"'), ';', '"'), want);
    }

    #[test]
    fn playlists_round_trip() {
        let dir = std::env::temp_dir().join(format!("consigliere-lists-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = [
            Entry { path: dir.join("a/ä.mp3"), seconds: 61, label: "Ä".into() },
            Entry { path: "/anderswo/b.mp3".into(), seconds: 2, label: "B".into() },
        ];
        for (name, text) in [("x.m3u", m3u(&list, Some(&dir), true)), ("x.pls", pls(&list, Some(&dir)))] {
            assert!(text.contains("a/ä.mp3") && !text.contains(&*dir.to_string_lossy()), "{text}");
            std::fs::write(dir.join(name), text).unwrap();
            let back = read_playlist(&dir.join(name)).unwrap();
            assert_eq!(back, [list[0].path.clone(), list[1].path.clone()]);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn html_is_escaped() {
        assert!(html("T", &["<b>".into()], &[]).contains("&lt;b&gt;"));
    }
}
