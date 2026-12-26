//! Cover pictures: made fit for all players before they go into a file, and `cover.jpg`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};

use crate::i18n::tr;
use crate::tags::Pic;
use crate::undo::Undo;

type Result<T> = std::result::Result<T, String>;

const QUALITY: u8 = 90;
pub const FRONT: u8 = 3;
pub const FILE: &str = "cover.jpg";

fn say<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Whether this is a plain (baseline) JPEG in grey or colour. Many players and car radios
/// cannot show the progressive kind, or the one with four colours for printing.
fn is_plain_jpeg(data: &[u8]) -> bool {
    if !data.starts_with(&[0xff, 0xd8]) {
        return false;
    }
    let mut p = 2;
    while let Some(&[0xff, mark]) = data.get(p..p + 2) {
        match mark {
            0xff => p += 1,
            0x01 | 0xd0..=0xd7 => p += 2,
            0xc0 => return matches!(data.get(p + 9), Some(1 | 3)),
            // Any other kind of frame, or the picture itself without one.
            0xc1..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf | 0xda => return false,
            _ => match data.get(p + 2..p + 4) {
                Some(l) => p += 2 + u16::from_be_bytes([l[0], l[1]]) as usize,
                None => return false,
            },
        }
    }
    false
}

/// Transparent places become white, as JPEG has no transparency.
fn on_white(picture: DynamicImage) -> RgbImage {
    if !picture.color().has_alpha() {
        return picture.into_rgb8();
    }
    let p = picture.into_rgba8();
    RgbImage::from_fn(p.width(), p.height(), |x, y| {
        let [r, g, b, a] = p.get_pixel(x, y).0;
        let mix = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        image::Rgb([mix(r), mix(g), mix(b)])
    })
}

/// A front cover as baseline JPEG, at most `max` pixels wide and high.
/// A picture that is fine already stays as it is, byte for byte.
pub fn prepare(data: Vec<u8>, max: u32) -> Result<Pic> {
    let mut decoder = ImageReader::new(std::io::Cursor::new(&data)).with_guessed_format().map_err(say)?.into_decoder().map_err(say)?;
    let turned = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(say)?;
    let fits = picture.width() <= max && picture.height() <= max;
    let data = if fits && turned == Orientation::NoTransforms && is_plain_jpeg(&data) {
        data
    } else {
        picture.apply_orientation(turned);
        if !fits {
            picture = picture.resize(max, max, image::imageops::FilterType::Lanczos3);
        }
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, QUALITY).encode_image(&on_white(picture)).map_err(say)?;
        out
    };
    Ok(Pic { kind: FRONT, mime: "image/jpeg".into(), description: String::new(), data })
}

/// Collects the covers of a batch and writes one `cover.jpg` per folder.
#[derive(Default)]
pub struct Folders {
    covers: HashMap<PathBuf, Vec<Vec<u8>>>,
}

impl Folders {
    pub fn add(&mut self, song: &Path, pictures: &[Pic]) {
        let (Some(folder), Some(p)) = (song.parent(), pictures.iter().find(|p| p.kind == FRONT)) else { return };
        let list = self.covers.entry(folder.to_path_buf()).or_default();
        if !list.contains(&p.data) {
            list.push(p.data.clone());
        }
    }

    /// `albums` says how many albums a folder holds. Returns messages for the log.
    pub fn write(self, albums: impl Fn(&Path) -> usize, max: u32, undo: &Undo) -> Vec<String> {
        let mut notes = Vec::new();
        for (folder, covers) in self.covers {
            let to = folder.join(FILE);
            let result = if covers.len() > 1 || albums(&folder) > 1 {
                Err(tr("nicht geschrieben, der Ordner enthält mehrere Alben", "not written, the folder holds several albums").to_string())
            } else {
                covers.into_iter().next().map_or(Ok(()), |c| prepare(c, max).and_then(|p| write_one(&to, &p.data, undo)))
            };
            if let Err(e) = result {
                notes.push(format!("{}: {e}", to.display()));
            }
        }
        notes
    }
}

fn write_one(to: &Path, data: &[u8], undo: &Undo) -> Result<()> {
    let there = to.exists();
    if there {
        if std::fs::read(to).map_err(say)? == data {
            return Ok(());
        }
        undo.record_whole(&to.canonicalize().map_err(say)?)?;
    }
    let temp = crate::convert::Temp(crate::undo::temp_name(to));
    std::fs::write(&temp.0, data).map_err(say)?;
    if there {
        // As everywhere in the program, the replaced file goes to the trash.
        crate::files::trash(to)?;
    }
    std::fs::rename(&temp.0, to).map_err(say)?;
    if there {
        undo.seal(to);
    } else {
        undo.created(to, data);
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        // The left half is transparent.
        let p = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 90, if x < w / 2 { 0 } else { 255 }]));
        p.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn covers_become_small_plain_jpegs() {
        let p = prepare(png(1600, 800), 1000).unwrap();
        assert_eq!((p.kind, p.mime.as_str()), (3, "image/jpeg"));
        assert!(is_plain_jpeg(&p.data));
        let picture = image::load_from_memory(&p.data).unwrap().into_rgb8();
        assert_eq!(picture.dimensions(), (1000, 500));
        assert!(picture.get_pixel(100, 100).0.iter().all(|&c| c > 245), "transparent places must be white");
        // Fine already: nothing is lost by packing it again.
        assert_eq!(prepare(p.data.clone(), 1000).unwrap().data, p.data);
        assert_ne!(prepare(p.data.clone(), 300).unwrap().data, p.data);
        assert!(prepare(b"no picture".to_vec(), 1000).is_err());
    }

    #[test]
    fn progressive_pictures_are_noticed() {
        let dir = std::env::temp_dir().join(format!("consigliere-cover-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut plain = prepare(png(64, 64), 1000).unwrap().data;
        assert!(is_plain_jpeg(&plain));
        let at = plain.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        plain[at + 1] = 0xc2;
        assert!(!is_plain_jpeg(&plain));

        // One file per folder, only if it holds one album.
        let undo = Undo::new();
        let pic = prepare(png(64, 64), 1000).unwrap();
        let mut f = Folders::default();
        f.add(&dir.join("a.mp3"), std::slice::from_ref(&pic));
        assert_eq!(f.write(|_| 2, 1000, &undo).len(), 1);
        assert!(!dir.join(FILE).exists());
        let mut f = Folders::default();
        f.add(&dir.join("a.mp3"), std::slice::from_ref(&pic));
        f.add(&dir.join("b.mp3"), std::slice::from_ref(&pic));
        assert_eq!(f.write(|_| 1, 1000, &undo), Vec::<String>::new());
        assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), pic.data);
        undo.entries()[0].restore().unwrap();
        assert!(!dir.join(FILE).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
