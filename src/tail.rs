//! The tags at the end of a file: APE, Lyrics3 and ID3v1.

use std::fs::File;
#[cfg(test)]
use std::io::Write;
use std::io::{Read, Seek, SeekFrom};

use crate::id3v2::{decode_text, latin1};

#[derive(Clone, Debug, PartialEq)]
pub struct ApeItem {
    pub key: String,
    /// Flags of the item; bits 1 and 2 say text (0), binary (1) or address (2).
    pub flags: u32,
    pub value: Vec<u8>,
}

impl ApeItem {
    pub fn is_binary(&self) -> bool {
        self.flags >> 1 & 3 == 1
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.value).split('\0').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("; ")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Id3v1 {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    pub comment: String,
    pub track: u8,
    pub genre: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Tail {
    /// Where the audio data ends and the tags begin.
    pub start: u64,
    pub ape: Option<Vec<ApeItem>>,
    pub lyrics3: Option<Vec<u8>>,
    pub id3v1: Option<Id3v1>,
}

fn at(file: &mut File, pos: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0; len];
    file.seek(SeekFrom::Start(pos))?;
    file.read_exact(&mut b)?;
    Ok(b)
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

const LYRICS3_LIMIT: u64 = 5100;

pub fn read(file: &mut File) -> std::io::Result<Tail> {
    let mut end = file.seek(SeekFrom::End(0))?;
    let mut tail = Tail::default();
    if end >= 128 {
        let b = at(file, end - 128, 128)?;
        if &b[..3] == b"TAG" {
            tail.id3v1 = Some(Id3v1::parse(&b));
            end -= 128;
        }
    }
    loop {
        if tail.ape.is_none() && end >= 32 {
            let footer = at(file, end - 32, 32)?;
            if &footer[..8] == b"APETAGEX" {
                let version = le32(&footer[8..]);
                let size = le32(&footer[12..]) as u64;
                let has_header = version >= 2000 && le32(&footer[20..]) & 0x8000_0000 != 0;
                let whole = size + if has_header { 32 } else { 0 };
                if size >= 32 && whole <= end {
                    let items = at(file, end - size, (size - 32) as usize)?;
                    tail.ape = Some(parse_ape(&items, le32(&footer[16..])));
                    end -= whole;
                    continue;
                }
            }
        }
        if tail.lyrics3.is_none() && end >= 20 {
            let mark = at(file, end - 15, 15)?;
            if &mark[6..] == b"LYRICS200" {
                let size = std::str::from_utf8(&mark[..6]).ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                if size >= 11 && size + 15 <= end && at(file, end - 15 - size, 11)? == b"LYRICSBEGIN" {
                    tail.lyrics3 = Some(at(file, end - 15 - size, (size + 15) as usize)?);
                    end -= size + 15;
                    continue;
                }
            } else if &mark[6..] == b"LYRICSEND" {
                let from = end.saturating_sub(LYRICS3_LIMIT + 20);
                let block = at(file, from, (end - from) as usize)?;
                if let Some(i) = block.windows(11).rposition(|w| w == b"LYRICSBEGIN") {
                    tail.lyrics3 = Some(block[i..].to_vec());
                    end = from + i as u64;
                    continue;
                }
            }
        }
        break;
    }
    tail.start = end;
    Ok(tail)
}

fn parse_ape(mut b: &[u8], count: u32) -> Vec<ApeItem> {
    let mut items = Vec::new();
    for _ in 0..count {
        if b.len() < 9 {
            break;
        }
        let size = le32(b) as usize;
        let flags = le32(&b[4..]);
        let Some(n) = b[8..].iter().position(|&c| c == 0) else { break };
        let value = 8 + n + 1;
        if size > b.len() - value {
            break;
        }
        items.push(ApeItem {
            key: String::from_utf8_lossy(&b[8..8 + n]).into_owned(),
            flags,
            value: b[value..value + size].to_vec(),
        });
        b = &b[value + size..];
    }
    items
}

fn ape_bytes(items: &[ApeItem]) -> Vec<u8> {
    if items.is_empty() {
        return Vec::new();
    }
    let mut body = Vec::new();
    for i in items {
        body.extend_from_slice(&(i.value.len() as u32).to_le_bytes());
        body.extend_from_slice(&i.flags.to_le_bytes());
        body.extend_from_slice(i.key.as_bytes());
        body.push(0);
        body.extend_from_slice(&i.value);
    }
    let frame = |flags: u32| {
        let mut h = b"APETAGEX".to_vec();
        for n in [2000, body.len() as u32 + 32, items.len() as u32, flags] {
            h.extend_from_slice(&n.to_le_bytes());
        }
        h.resize(32, 0);
        h
    };
    let mut out = frame(0xa000_0000);
    out.extend_from_slice(&body);
    out.extend(frame(0x8000_0000));
    out
}

impl Id3v1 {
    fn parse(b: &[u8]) -> Self {
        let text = |r: std::ops::Range<usize>| {
            let part = &b[r];
            let part = &part[..part.iter().position(|&c| c == 0).unwrap_or(part.len())];
            decode_text(0, part).trim_end().to_string()
        };
        let numbered = b[125] == 0 && b[126] != 0;
        Id3v1 {
            title: text(3..33),
            artist: text(33..63),
            album: text(63..93),
            year: text(93..97),
            comment: text(97..if numbered { 125 } else { 127 }),
            track: if numbered { b[126] } else { 0 },
            genre: b[127],
        }
    }

    /// How the tag looks once it is stored, with shortened texts.
    pub fn stored(&self) -> Self {
        Self::parse(&self.to_bytes())
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = b"TAG".to_vec();
        for (s, n) in [(&self.title, 30), (&self.artist, 30), (&self.album, 30), (&self.year, 4), (&self.comment, 28)] {
            let mut b = latin1(s);
            b.resize(n, 0);
            out.extend(b);
        }
        out.extend([0, self.track, self.genre]);
        out
    }
}

impl Tail {
    /// Bytes of all tags at the end of the file.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.ape.as_deref().map(ape_bytes).unwrap_or_default();
        out.extend(self.lyrics3.iter().flatten());
        out.extend(self.id3v1.iter().flat_map(Id3v1::to_bytes));
        out
    }

    /// Replaces the tags at the end; the audio in front is not touched.
    #[cfg(test)]
    fn write(&self, file: &mut File) -> std::io::Result<()> {
        let bytes = self.to_bytes();
        file.seek(SeekFrom::Start(self.start))?;
        file.write_all(&bytes)?;
        file.set_len(self.start + bytes.len() as u64)
    }

    pub fn set_ape(&mut self, key: &str, value: &str) {
        let items = self.ape.get_or_insert_with(Vec::new);
        items.retain(|i| !i.key.eq_ignore_ascii_case(key));
        if !value.is_empty() {
            items.push(ApeItem { key: key.to_string(), flags: 0, value: value.as_bytes().to_vec() });
        }
    }

    /// The lyrics text of a Lyrics3 block, either version.
    pub fn lyrics3_text(&self) -> Option<String> {
        let block = self.lyrics3.as_ref()?;
        let body = &block[11.min(block.len())..];
        if block.ends_with(b"LYRICSEND") {
            return Some(decode_text(0, &body[..body.len().saturating_sub(9)]));
        }
        let mut rest = &body[..body.len().saturating_sub(15)];
        while rest.len() >= 8 {
            let size: usize = std::str::from_utf8(&rest[3..8]).ok()?.parse().ok()?;
            let value = rest.get(8..8 + size)?;
            if &rest[..3] == b"LYR" {
                return Some(decode_text(0, value));
            }
            rest = &rest[8 + size..];
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, content: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("consigliere-tail-{}-{name}", std::process::id()));
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn all_three_tags_round_trip() {
        let audio = vec![7u8; 500];
        let mut content = audio.clone();
        let lyrics = b"LYRICSBEGINLYR00005Hallo000024LYRICS200".to_vec();
        content.extend_from_slice(&lyrics);
        let p = temp("all", &content);
        let mut file = File::options().read(true).write(true).open(&p).unwrap();
        let mut tail = read(&mut file).unwrap();
        assert_eq!(tail.start, 500);
        assert_eq!(tail.lyrics3_text().unwrap(), "Hallo");
        tail.set_ape("Title", "Größe");
        tail.id3v1 = Some(Id3v1 { title: "Größe".into(), track: 7, genre: 17, ..Default::default() });
        tail.write(&mut file).unwrap();
        let again = read(&mut file).unwrap();
        assert_eq!(again.start, 500);
        assert_eq!(again.ape.as_ref().unwrap()[0].text(), "Größe");
        assert_eq!(again.lyrics3, Some(lyrics));
        assert_eq!(again.id3v1, tail.id3v1);
        Tail { start: 500, ..Default::default() }.write(&mut file).unwrap();
        drop(file);
        assert_eq!(std::fs::read(&p).unwrap(), audio);
        std::fs::remove_file(p).unwrap();
    }
}
