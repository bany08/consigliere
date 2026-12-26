//! Taking back changes to files. Before a file is replaced, everything in it that is
//! not sound is kept in a folder of its own. Together with the sound, which never
//! changes, the old file can be put together again, byte for byte.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use md5::{Digest, Md5};

use crate::audio;
use crate::i18n::tr;

type Result<T> = std::result::Result<T, String>;

fn say<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[derive(Debug, Clone, Copy)]
enum Part {
    /// Still in the changed file.
    Sound { from: u64, len: u64 },
    /// The next bytes of the kept file.
    Kept { len: u64 },
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    /// `None` for a file that did not exist before.
    kept: Option<PathBuf>,
    parts: Vec<Part>,
    /// Checksum of the whole old file, or of the new one if there was no old one.
    sum: String,
    modified: SystemTime,
    /// Size and time after the change, to notice changes by other programs.
    after: Option<(u64, SystemTime)>,
}

/// Everything one action changed.
#[derive(Debug)]
pub struct Undo {
    dir: PathBuf,
    list: Mutex<Vec<Entry>>,
    bytes: AtomicU64,
}

fn base() -> PathBuf {
    if cfg!(test) { std::env::temp_dir() } else { dirs::cache_dir().unwrap_or_else(std::env::temp_dir) }.join("consigliere")
}

/// Removes what a crash may have left behind. Newer folders can belong to a second window.
pub fn clean_up() {
    for e in std::fs::read_dir(base()).into_iter().flatten().flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d > Duration::from_secs(2 * 24 * 3600)));
        if old && e.file_name().to_string_lossy().starts_with("undo-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Copies `len` bytes and adds them to the checksum.
fn pass(from: &mut File, len: u64, mut to: Option<&mut File>, hash: &mut Md5) -> std::io::Result<()> {
    let mut left = len;
    let mut b = vec![0; 1 << 16];
    while left > 0 {
        let n = b.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        from.read_exact(&mut b[..n])?;
        hash.update(&b[..n]);
        if let Some(t) = to.as_deref_mut() {
            t.write_all(&b[..n])?;
        }
        left -= n as u64;
    }
    Ok(())
}

fn hex(hash: Md5) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl Undo {
    pub fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = base().join(format!("undo-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        Undo { dir, list: Mutex::default(), bytes: AtomicU64::new(0) }
    }

    fn list(&self) -> std::sync::MutexGuard<'_, Vec<Entry>> {
        self.list.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_empty(&self) -> bool {
        self.list().is_empty()
    }

    /// Space the kept parts take on the disk.
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub fn entries(&self) -> Vec<Entry> {
        self.list().clone()
    }

    /// Keeps what is needed to turn `new` into `old` again. `new` takes the place of `old` afterwards.
    pub fn record(&self, old: &Path, new: &Path) -> Result<()> {
        let (a, b) = (audio::ranges(old)?, audio::ranges(new)?);
        let same = a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| x.1 == y.1);
        let sound: Vec<_> = if same { a.into_iter().zip(b).map(|((from, len), (now, _))| (from, now, len)).collect() } else { Vec::new() };
        self.keep(old, &sound)
    }

    /// Keeps a whole file that is going to be replaced.
    pub fn record_whole(&self, old: &Path) -> Result<()> {
        self.keep(old, &[])
    }

    /// `sound`: place in the old file, place in the new file, length.
    fn keep(&self, old: &Path, sound: &[(u64, u64, u64)]) -> Result<()> {
        std::fs::create_dir_all(&self.dir).map_err(say)?;
        let mut list = self.list();
        let kept = self.dir.join(list.len().to_string());
        let mut input = File::open(old).map_err(say)?;
        let meta = input.metadata().map_err(say)?;
        let mut out = File::create(&kept).map_err(say)?;
        let mut hash = Md5::new();
        let (mut pos, mut bytes) = (0, 0);
        let mut parts = Vec::new();
        for &(from, now, len) in sound.iter().chain([&(meta.len(), 0, 0)]) {
            let gap = from.checked_sub(pos).ok_or("overlapping parts")?;
            pass(&mut input, gap, Some(&mut out), &mut hash).map_err(say)?;
            pass(&mut input, len, None, &mut hash).map_err(say)?;
            parts.extend([Part::Kept { len: gap }, Part::Sound { from: now, len }]);
            pos = from + len;
            bytes += gap;
        }
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        list.push(Entry {
            path: old.to_path_buf(),
            kept: Some(kept),
            parts,
            sum: hex(hash),
            modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            after: None,
        });
        Ok(())
    }

    /// Notes a file that did not exist before.
    pub fn created(&self, path: &Path, content: &[u8]) {
        let mut hash = Md5::new();
        hash.update(content);
        self.list().push(Entry { path: path.to_path_buf(), kept: None, parts: Vec::new(), sum: hex(hash), modified: SystemTime::UNIX_EPOCH, after: None });
    }

    /// The change of this file did not happen after all.
    pub fn forget(&self, path: &Path) {
        let mut list = self.list();
        if let Some(i) = list.iter().rposition(|e| e.path == path) {
            list.remove(i);
        }
    }

    /// Remembers how the finished file looks.
    pub fn seal(&self, path: &Path) {
        let Ok(path) = path.canonicalize() else { return };
        let now = std::fs::metadata(&path).and_then(|m| Ok((m.len(), m.modified()?))).ok();
        self.list().iter_mut().filter(|e| e.path == path).for_each(|e| e.after = now);
    }
}

impl Drop for Undo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        // Succeeds only if nothing else is in there.
        let _ = std::fs::remove_dir(base());
    }
}

impl Entry {
    /// Whether the file came into being with the change.
    pub fn is_new(&self) -> bool {
        self.kept.is_none()
    }

    /// Puts the old file back.
    pub fn restore(&self) -> Result<()> {
        let foreign = || tr("Die Datei wurde inzwischen anders geändert und bleibt, wie sie ist.", "The file was changed in the meantime and stays as it is.").to_string();
        let Some(kept) = &self.kept else {
            let mut hash = Md5::new();
            hash.update(std::fs::read(&self.path).map_err(say)?);
            return if hex(hash) == self.sum { std::fs::remove_file(&self.path).map_err(say) } else { Err(foreign()) };
        };
        let meta = std::fs::metadata(&self.path).map_err(say)?;
        if self.after.is_some_and(|a| a != (meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH))) {
            return Err(foreign());
        }
        let temp = crate::convert::Temp(temp_name(&self.path));
        let mut out = File::create(&temp.0).map_err(say)?;
        let (mut kept, mut now) = (File::open(kept).map_err(say)?, File::open(&self.path).map_err(say)?);
        let mut hash = Md5::new();
        for p in &self.parts {
            match *p {
                Part::Kept { len } => pass(&mut kept, len, Some(&mut out), &mut hash),
                Part::Sound { from, len } => now.seek(SeekFrom::Start(from)).and_then(|_| pass(&mut now, len, Some(&mut out), &mut hash)),
            }
            .map_err(say)?;
        }
        if hex(hash) != self.sum {
            return Err(foreign());
        }
        out.sync_all().and_then(|_| out.set_modified(self.modified)).map_err(say)?;
        drop((out, now));
        std::fs::set_permissions(&temp.0, meta.permissions()).map_err(say)?;
        std::fs::rename(&temp.0, &self.path).map_err(say)
    }
}

/// Name for a second file next to this one; such files are never shown in the list.
pub fn temp_name(path: &Path) -> PathBuf {
    path.with_file_name(format!(".consigliere-{}-{}", std::process::id(), path.file_name().unwrap_or_default().to_string_lossy()))
}
