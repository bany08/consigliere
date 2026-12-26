//! Renaming, moving and sorting files into folders. Nothing is overwritten
//! without the replaced file going to the trash first.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::text::wildcard;

pub type Result<T> = std::result::Result<T, String>;

/// Longest name most file systems accept, in bytes.
const MAX_NAME: usize = 255;

pub fn trash(path: &Path) -> Result<()> {
    trash::delete(path).map_err(|e| e.to_string())
}

/// Full path for a new name. The name may contain folders separated by `/`;
/// they are created below the file's own folder.
pub fn renamed_path(old: &Path, name: &str, lower_extension: bool) -> Option<PathBuf> {
    let mut ext = old.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    if lower_extension {
        ext = ext.to_lowercase();
    }
    let parts: Vec<String> = name
        .split('/')
        .map(|p| p.trim().trim_end_matches('.').trim_end().to_string())
        .filter(|p| !p.is_empty() && p != "..")
        .collect();
    let (last, folders) = parts.split_last()?;
    let mut out = old.parent()?.to_path_buf();
    out.extend(folders.iter().map(|f| shorten(f, MAX_NAME)));
    out.push(format!("{}.{ext}", shorten(last, MAX_NAME - ext.len() - 1)));
    Some(out)
}

fn shorten(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end()
}

/// Same file under two spellings, as on systems that ignore upper and lower case.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() && a == b)
}

pub fn rename(old: &Path, new: &Path) -> Result<()> {
    if old == new {
        return Ok(());
    }
    if new.exists() && !same_file(old, new) {
        return Err(tr("Eine Datei mit diesem Namen gibt es schon.", "A file with this name already exists.").into());
    }
    if let Some(folder) = new.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    move_file(old, new)
}

/// Moves, also between two disks. The original is removed only after a complete copy.
fn move_file(old: &Path, new: &Path) -> Result<()> {
    match std::fs::rename(old, new) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            copy_file(old, new)?;
            std::fs::remove_file(old).map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn copy_file(old: &Path, new: &Path) -> Result<()> {
    let done = std::fs::copy(old, new).and_then(|n| {
        let want = std::fs::metadata(old)?.len();
        if n == want { Ok(()) } else { Err(std::io::Error::other("incomplete copy")) }
    });
    if let Err(e) = done {
        let _ = std::fs::remove_file(new);
        return Err(e.to_string());
    }
    if let Ok(t) = std::fs::metadata(old).and_then(|m| m.modified()) {
        let _ = std::fs::File::options().write(true).open(new).and_then(|f| f.set_modified(t));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Action {
    Copy,
    Move,
    Link,
}

/// Puts a file into a folder; used for duplicates and restructuring.
pub fn place(old: &Path, new: &Path, action: Action, overwrite: bool) -> Result<()> {
    if same_file(old, new) {
        return Ok(());
    }
    if new.symlink_metadata().is_ok() {
        if !overwrite {
            return Err(tr("Ziel gibt es schon, übersprungen.", "Target exists, skipped.").into());
        }
        trash(new)?;
    }
    if let Some(folder) = new.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    match action {
        Action::Copy => copy_file(old, new),
        Action::Move => move_file(old, new),
        Action::Link => link(old, new),
    }
}

#[cfg(unix)]
fn link(old: &Path, new: &Path) -> Result<()> {
    std::os::unix::fs::symlink(old, new).map_err(|e| e.to_string())
}

#[cfg(windows)]
fn link(old: &Path, new: &Path) -> Result<()> {
    std::os::windows::fs::symlink_file(old, new).map_err(|e| e.to_string())
}

// ------------------------------------------------------------ restructuring

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Which {
    All,
    Correct,
    Missing,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub levels: Vec<String>,
    pub root: PathBuf,
    pub fix_illegal: bool,
    pub case_sensitive: bool,
    pub overwrite: bool,
    pub remove_empty: bool,
    /// Masks separated by `;`; an entry like `\covers` takes a whole folder along.
    pub other_files: String,
    pub which: Which,
    pub action: Action,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            levels: vec!["%*AR,1,1%".into(), "%AR%".into(), "%Y% - %L%".into()],
            root: PathBuf::new(),
            fix_illegal: true,
            case_sensitive: false,
            overwrite: true,
            remove_empty: false,
            other_files: String::new(),
            which: Which::All,
            action: Action::Move,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub from: PathBuf,
    /// Folder names below the root.
    pub folders: Vec<String>,
    /// Some value was missing; its place is marked N/A.
    pub missing: bool,
    pub leave_out: bool,
}

pub const MISSING: &str = "N/A";

impl Plan {
    /// `levels` are the expanded folder names, one per level.
    pub fn new(from: &Path, levels: Vec<String>) -> Self {
        let mut missing = false;
        let folders = levels
            .into_iter()
            .map(|l| {
                let l = l.trim().trim_end_matches('.').trim().to_string();
                // A level such as "%Y% - %L%" with nothing filled in leaves only its separators.
                if l.chars().any(char::is_alphanumeric) {
                    l
                } else {
                    missing = true;
                    "N_A".to_string()
                }
            })
            .collect();
        Plan { from: from.to_path_buf(), folders, missing, leave_out: false }
    }

    pub fn target(&self, root: &Path) -> PathBuf {
        let mut p = root.to_path_buf();
        p.extend(&self.folders);
        p.push(self.from.file_name().unwrap_or_default());
        p
    }
}

/// Gives folders that differ only in upper and lower case the first spelling.
pub fn unify_case(plans: &mut [Plan]) {
    let mut seen: HashMap<Vec<String>, String> = HashMap::new();
    for p in plans {
        let mut key = Vec::new();
        for f in &mut p.folders {
            key.push(f.to_lowercase());
            *f = seen.entry(key.clone()).or_insert_with(|| f.clone()).clone();
        }
    }
}

/// Carries out the plan and returns one line per file for the log.
pub fn carry_out(plans: &[Plan], o: &Options, mut step: impl FnMut(usize) -> bool) -> Vec<(PathBuf, PathBuf, Result<()>)> {
    let mut log = Vec::new();
    let mut taken: HashSet<PathBuf> = HashSet::new();
    let mut folders: HashMap<PathBuf, PathBuf> = HashMap::new();
    for (n, p) in plans.iter().enumerate() {
        if !step(n) {
            break;
        }
        let wanted = match o.which {
            Which::All => true,
            Which::Correct => !p.missing,
            Which::Missing => p.missing,
        };
        if p.leave_out || !wanted {
            continue;
        }
        let mut target = p.target(&o.root);
        // Two files of this run must never replace each other.
        let mut number = 2;
        while taken.contains(&target) {
            let name = crate::vars::stem(&p.from);
            let ext = crate::tags::extension(&p.from);
            target.set_file_name(format!("{name} ({number}).{ext}"));
            number += 1;
        }
        taken.insert(target.clone());
        let result = place(&p.from, &target, o.action, o.overwrite);
        if result.is_ok() {
            if let (Some(a), Some(b)) = (p.from.parent(), target.parent()) {
                folders.entry(a.to_path_buf()).or_insert_with(|| b.to_path_buf());
            }
        }
        log.push((p.from.clone(), target, result));
    }
    for (old, new) in &folders {
        if old != new {
            for (from, to) in companions(old, new, &o.other_files) {
                let result = place(&from, &to, o.action, o.overwrite);
                log.push((from, to, result));
            }
        }
    }
    if o.remove_empty && o.action == Action::Move {
        for old in folders.keys() {
            remove_empty(old, &o.root);
        }
    }
    log
}

/// Pictures, playlists and other files that go along with the music.
fn companions(old: &Path, new: &Path, masks: &str) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    for mask in masks.split(';').map(str::trim).filter(|m| !m.is_empty()) {
        if let Some(folder) = mask.strip_prefix(['\\', '/']) {
            let from = old.join(folder);
            if folder.is_empty() || Path::new(folder).components().any(|c| !matches!(c, Component::Normal(_))) || !from.is_dir() {
                continue;
            }
            let files = walkdir::WalkDir::new(&from).into_iter().flatten().filter(|e| e.file_type().is_file());
            out.extend(files.filter_map(|e| Some((e.path().to_path_buf(), new.join(e.path().strip_prefix(old).ok()?)))));
        } else {
            let files = std::fs::read_dir(old).into_iter().flatten().flatten().filter(|e| e.path().is_file());
            out.extend(files.filter(|e| wildcard(mask, &e.file_name().to_string_lossy())).map(|e| (e.path(), new.join(e.file_name()))));
        }
    }
    out
}

/// Removes the folder and its parents while they are empty; never the root itself.
fn remove_empty(folder: &Path, root: &Path) {
    let mut f = folder;
    while f != root && std::fs::remove_dir(f).is_ok() {
        match f.parent() {
            Some(p) => f = p,
            None => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("consigliere-files-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn new_names_are_safe() {
        let old = Path::new("/m/Alt.MP3");
        assert_eq!(renamed_path(old, "01.Neu", true).unwrap(), Path::new("/m/01.Neu.mp3"));
        assert_eq!(renamed_path(old, "../../x", true).unwrap(), Path::new("/m/x.mp3"));
        assert_eq!(renamed_path(old, "CD1/Neu. ", false).unwrap(), Path::new("/m/CD1/Neu.MP3"));
        assert_eq!(renamed_path(old, " . ", true), None);
        let long = renamed_path(old, &"ü".repeat(300), true).unwrap();
        assert!(long.file_name().unwrap().len() <= MAX_NAME);
    }

    #[test]
    fn rename_never_overwrites() {
        let d = folder("rename");
        std::fs::write(d.join("a.mp3"), "a").unwrap();
        std::fs::write(d.join("b.mp3"), "b").unwrap();
        assert!(rename(&d.join("a.mp3"), &d.join("b.mp3")).is_err());
        rename(&d.join("a.mp3"), &d.join("neu/c.mp3")).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("neu/c.mp3")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(d.join("b.mp3")).unwrap(), "b");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn restructure_moves_and_keeps_colliding_files() {
        let d = folder("build");
        for (p, t) in [("x/a.mp3", "1"), ("y/a.mp3", "2"), ("y/cover.jpg", "3")] {
            std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
            std::fs::write(d.join(p), t).unwrap();
        }
        let mut plans = vec![
            Plan::new(&d.join("x/a.mp3"), vec!["A".into(), "Abba".into()]),
            Plan::new(&d.join("y/a.mp3"), vec!["a".into(), "ABBA".into()]),
        ];
        unify_case(&mut plans);
        assert_eq!(plans[1].folders, ["A", "Abba"]);
        let o = Options { root: d.join("neu"), other_files: "*.jpg".into(), remove_empty: true, ..Default::default() };
        let log = carry_out(&plans, &o, |_| true);
        assert!(log.iter().all(|l| l.2.is_ok()), "{log:?}");
        assert_eq!(std::fs::read_to_string(d.join("neu/A/Abba/a.mp3")).unwrap(), "1");
        assert_eq!(std::fs::read_to_string(d.join("neu/A/Abba/a (2).mp3")).unwrap(), "2");
        assert!(d.join("neu/A/Abba/cover.jpg").exists());
        assert!(!d.join("x").exists() && !d.join("y").exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn missing_values_are_marked() {
        let p = Plan::new(Path::new("/m/a.mp3"), vec!["A".into(), " - ".into()]);
        assert!(p.missing);
        assert_eq!(p.folders[1], "N_A");
    }
}
