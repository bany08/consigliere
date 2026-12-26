//! Reading and writing ID3v2 tags (2.2, 2.3 and 2.4).
//!
//! Frames this program does not know are kept byte for byte, so nothing another
//! program stored gets lost when a title is corrected.

use std::io::{Read, Seek, SeekFrom};

#[derive(Clone, Debug)]
pub struct Frame {
    pub id: [u8; 4],
    pub flags: [u8; 2],
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Tag {
    /// 3 or 4; version 2.2 is raised to 3 while reading.
    pub major: u8,
    pub frames: Vec<Frame>,
    /// Bytes the tag takes up in the file, with header and padding.
    pub total: u64,
}

const V22: &[(&[u8; 3], &[u8; 4])] = &[
    (b"TT1", b"TIT1"), (b"TT2", b"TIT2"), (b"TT3", b"TIT3"), (b"TP1", b"TPE1"), (b"TP2", b"TPE2"),
    (b"TP3", b"TPE3"), (b"TP4", b"TPE4"), (b"TAL", b"TALB"), (b"TRK", b"TRCK"), (b"TPA", b"TPOS"),
    (b"TYE", b"TYER"), (b"TCO", b"TCON"), (b"COM", b"COMM"), (b"TCM", b"TCOM"), (b"TEN", b"TENC"),
    (b"TCR", b"TCOP"), (b"TLA", b"TLAN"), (b"TOA", b"TOPE"), (b"TPB", b"TPUB"), (b"TBP", b"TBPM"),
    (b"TOT", b"TOAL"), (b"TOR", b"TORY"), (b"WXX", b"WXXX"), (b"TXX", b"TXXX"), (b"ULT", b"USLT"),
    (b"TXT", b"TEXT"), (b"TOL", b"TOLY"), (b"TOF", b"TOFN"), (b"TRC", b"TSRC"), (b"TSS", b"TSSE"),
    (b"TMT", b"TMED"), (b"TKE", b"TKEY"), (b"IPL", b"IPLS"), (b"WCM", b"WCOM"), (b"WCP", b"WCOP"),
    (b"WAF", b"WOAF"), (b"WAR", b"WOAR"), (b"WAS", b"WOAS"), (b"WPB", b"WPUB"), (b"TSP", b"TSOP"),
    (b"TSA", b"TSOA"), (b"TST", b"TSOT"), (b"TS2", b"TSO2"), (b"TSC", b"TSOC"), (b"TCP", b"TCMP"),
    (b"TDA", b"TDAT"), (b"TIM", b"TIME"), (b"TLE", b"TLEN"), (b"UFI", b"UFID"), (b"CNT", b"PCNT"),
    (b"POP", b"POPM"), (b"GEO", b"GEOB"),
];

fn synchsafe(b: &[u8]) -> usize {
    b[..4].iter().fold(0, |n, &x| (n << 7) | (x & 0x7f) as usize)
}

fn to_synchsafe(n: usize) -> [u8; 4] {
    [(n >> 21) as u8 & 0x7f, (n >> 14) as u8 & 0x7f, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]
}

fn big_endian(b: &[u8]) -> usize {
    b.iter().fold(0, |n, &x| (n << 8) | x as usize)
}

fn undo_unsync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        out.push(data[i]);
        if data[i] == 0xff && data.get(i + 1) == Some(&0) {
            i += 1;
        }
        i += 1;
    }
    out
}

fn valid_id(id: &[u8]) -> bool {
    id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// Size of the tag at the start of the file, 0 if there is none.
pub fn size_at_start<R: Read + Seek>(file: &mut R) -> std::io::Result<u64> {
    let mut h = [0u8; 10];
    file.seek(SeekFrom::Start(0))?;
    if file.read_exact(&mut h).is_err() || &h[..3] != b"ID3" || h[3] == 0xff || h[6..10].iter().any(|b| b & 0x80 != 0) {
        return Ok(0);
    }
    let footer = if h[3] == 4 && h[5] & 0x10 != 0 { 10 } else { 0 };
    Ok((10 + synchsafe(&h[6..]) + footer) as u64)
}

pub fn read<R: Read + Seek>(file: &mut R) -> std::io::Result<Option<Tag>> {
    let total = size_at_start(file)?;
    if total == 0 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut raw = Vec::new();
    file.take(total).read_to_end(&mut raw)?;
    Ok(Some(parse(&raw, total)))
}

pub fn parse(raw: &[u8], total: u64) -> Tag {
    let version = raw[3];
    let tag_flags = raw[5];
    let end = (10 + synchsafe(&raw[6..])).min(raw.len());
    let mut body = raw[10..end].to_vec();
    if tag_flags & 0x80 != 0 && version < 4 {
        body = undo_unsync(&body);
    }
    let mut pos = 0;
    if tag_flags & 0x40 != 0 && version >= 3 && body.len() >= 4 {
        pos = if version == 4 { synchsafe(&body) } else { 4 + big_endian(&body[..4]) };
    }
    let mut tag = Tag { major: if version == 4 { 4 } else { 3 }, frames: Vec::new(), total };
    if version == 2 {
        while pos + 6 <= body.len() && valid_id(&body[pos..pos + 3]) {
            let size = big_endian(&body[pos + 3..pos + 6]);
            let id: [u8; 3] = body[pos..pos + 3].try_into().unwrap_or_default();
            let start = pos + 6;
            pos = start + size;
            if pos > body.len() {
                break;
            }
            let data = &body[start..pos];
            if &id == b"PIC" && data.len() > 5 {
                let mime: &[u8] = if &data[1..4] == b"PNG" { b"image/png\0" } else { b"image/jpeg\0" };
                let mut apic = vec![data[0]];
                apic.extend_from_slice(mime);
                apic.extend_from_slice(&data[4..]);
                tag.frames.push(Frame { id: *b"APIC", flags: [0; 2], data: apic });
            } else if let Some((_, new)) = V22.iter().find(|(old, _)| **old == id) {
                tag.frames.push(Frame { id: **new, flags: [0; 2], data: data.to_vec() });
            }
        }
        return tag;
    }
    while pos + 10 <= body.len() && valid_id(&body[pos..pos + 4]) {
        let raw_size = &body[pos + 4..pos + 8];
        let mut size = if version == 4 { synchsafe(raw_size) } else { big_endian(raw_size) };
        // Some programs wrote plain sizes into 2.4 tags; take the reading that ends at a frame.
        if version == 4 && size > 127 {
            let plain = big_endian(raw_size);
            let fits = |s: usize| {
                let next = pos + 10 + s;
                next == body.len() || (next + 4 <= body.len() && (valid_id(&body[next..next + 4]) || body[next] == 0))
            };
            if plain != size && !fits(size) && fits(plain) {
                size = plain;
            }
        }
        let id: [u8; 4] = body[pos..pos + 4].try_into().unwrap_or_default();
        let mut flags = [body[pos + 8], body[pos + 9]];
        let start = pos + 10;
        pos = start + size;
        if pos > body.len() {
            break;
        }
        let mut data = body[start..pos].to_vec();
        if version == 4 && flags[1] & 0x02 != 0 {
            data = undo_unsync(&data);
            flags[1] &= !0x02;
            // The length in front counts the bytes without this protection and stays valid.
        }
        tag.frames.push(Frame { id, flags, data });
    }
    tag
}

impl Frame {
    /// Content without extra header bytes; `None` if packed or encrypted.
    fn content(&self, major: u8) -> Option<&[u8]> {
        if major == 4 {
            if self.flags[1] & 0x0c != 0 {
                return None;
            }
            let skip = usize::from(self.flags[1] & 0x40 != 0) + if self.flags[1] & 1 != 0 { 4 } else { 0 };
            self.data.get(skip..)
        } else {
            if self.flags[1] & 0xc0 != 0 {
                return None;
            }
            self.data.get(usize::from(self.flags[1] & 0x20 != 0)..)
        }
    }
}

pub fn decode_text(encoding: u8, b: &[u8]) -> String {
    match encoding {
        1 | 2 => {
            let (little, b) = match b {
                [0xff, 0xfe, rest @ ..] => (true, rest),
                [0xfe, 0xff, rest @ ..] => (false, rest),
                _ => (encoding == 1, b),
            };
            let units: Vec<u16> = b
                .chunks_exact(2)
                .map(|c| if little { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
                .collect();
            String::from_utf16_lossy(&units).replace('\u{feff}', "")
        }
        3 => String::from_utf8_lossy(b).into_owned(),
        _ => b.iter().map(|&c| c as char).collect(),
    }
}

/// Splits at the first terminator of the encoding.
fn split_terminated(encoding: u8, b: &[u8]) -> (&[u8], &[u8]) {
    if encoding == 1 || encoding == 2 {
        let mut i = 0;
        while i + 1 < b.len() {
            if b[i] == 0 && b[i + 1] == 0 {
                return (&b[..i], &b[i + 2..]);
            }
            i += 2;
        }
        (b, &[])
    } else {
        match b.iter().position(|&c| c == 0) {
            Some(i) => (&b[..i], &b[i + 1..]),
            None => (b, &[]),
        }
    }
}

fn encode_text(major: u8, s: &str) -> Vec<u8> {
    if major == 4 {
        return s.as_bytes().to_vec();
    }
    let mut out = vec![0xff, 0xfe];
    out.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

fn encoding_byte(major: u8) -> u8 {
    if major == 4 { 3 } else { 1 }
}

fn terminator(major: u8) -> &'static [u8] {
    if major == 4 { &[0] } else { &[0, 0] }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pic {
    pub kind: u8,
    pub mime: String,
    pub description: String,
    pub data: Vec<u8>,
}

impl Tag {
    pub fn new(major: u8) -> Self {
        Tag { major, frames: Vec::new(), total: 0 }
    }

    fn contents<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a [u8]> + 'a {
        self.frames.iter().filter(move |f| f.id == *id.as_bytes()).filter_map(|f| f.content(self.major)).filter(|c| !c.is_empty())
    }

    pub fn text(&self, id: &str) -> Option<String> {
        let c = self.contents(id).next()?;
        let whole = decode_text(c[0], &c[1..]);
        let parts: Vec<&str> = whole.trim_end_matches('\0').split('\0').filter(|p| !p.is_empty()).collect();
        Some(parts.join("; "))
    }

    /// Pairs of description and value from TXXX or WXXX frames.
    pub fn user(&self, id: &str) -> Vec<(String, String)> {
        self.contents(id)
            .map(|c| {
                let (name, value) = split_terminated(c[0], &c[1..]);
                // An address is always plain text, whatever the description uses.
                let value = decode_text(if id == "WXXX" { 0 } else { c[0] }, value);
                (decode_text(c[0], name), value.trim_end_matches('\0').replace('\0', "; "))
            })
            .collect()
    }

    /// COMM or USLT entries as (description, text).
    pub fn language_texts(&self, id: &str) -> Vec<(String, String)> {
        self.contents(id)
            .filter(|c| c.len() >= 4)
            .map(|c| {
                let (name, value) = split_terminated(c[0], &c[4..]);
                (decode_text(c[0], name), decode_text(c[0], value).trim_end_matches('\0').to_string())
            })
            .collect()
    }

    pub fn url(&self, id: &str) -> Option<String> {
        let c = self.contents(id).next()?;
        Some(decode_text(0, split_terminated(0, c).0))
    }

    /// Role and name pairs of the people list.
    pub fn people(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for id in ["TIPL", "TMCL", "IPLS"] {
            for c in self.contents(id) {
                let whole = decode_text(c[0], &c[1..]);
                let parts: Vec<&str> = whole.trim_end_matches('\0').split('\0').collect();
                out.extend(parts.chunks(2).map(|p| (p[0].to_string(), p.get(1).unwrap_or(&"").to_string())));
            }
        }
        out.retain(|(role, name)| !role.is_empty() || !name.is_empty());
        out
    }

    pub fn pictures(&self) -> Vec<Pic> {
        self.contents("APIC")
            .filter_map(|c| {
                let (mime, rest) = split_terminated(0, &c[1..]);
                let (&kind, rest) = rest.split_first()?;
                let (description, data) = split_terminated(c[0], rest);
                Some(Pic { kind, mime: decode_text(0, mime), description: decode_text(c[0], description), data: data.to_vec() })
            })
            .collect()
    }

    pub fn picture_count(&self) -> usize {
        self.contents("APIC").count()
    }

    fn push(&mut self, id: &str, data: Vec<u8>) {
        let mut name = [0; 4];
        name.copy_from_slice(id.as_bytes());
        self.frames.push(Frame { id: name, flags: [0; 2], data });
    }

    pub fn remove(&mut self, id: &str) {
        self.frames.retain(|f| f.id != *id.as_bytes());
    }

    pub fn set_text(&mut self, id: &str, value: &str) {
        self.remove(id);
        if !value.is_empty() {
            let mut d = vec![encoding_byte(self.major)];
            d.extend(encode_text(self.major, value));
            self.push(id, d);
        }
    }

    pub fn set_url(&mut self, id: &str, value: &str) {
        self.remove(id);
        if !value.is_empty() {
            self.push(id, latin1(value));
        }
    }

    /// Sets a TXXX or WXXX entry. The description is compared without upper/lower case.
    pub fn set_user(&mut self, id: &str, description: &str, value: &str) {
        let major = self.major;
        self.frames.retain(|f| {
            if f.id != *id.as_bytes() {
                return true;
            }
            match f.content(major) {
                Some(c) if !c.is_empty() => {
                    let name = decode_text(c[0], split_terminated(c[0], &c[1..]).0);
                    !name.eq_ignore_ascii_case(description)
                }
                _ => true,
            }
        });
        if !value.is_empty() {
            let mut d = vec![encoding_byte(major)];
            d.extend(encode_text(major, description));
            d.extend(terminator(major));
            d.extend(if id == "WXXX" { latin1(value) } else { encode_text(major, value) });
            self.push(id, d);
        }
    }

    /// Sets the entry of COMM or USLT that `language_texts` shows; others stay.
    pub fn set_language_text(&mut self, id: &str, language: &str, description: &str, value: &str) {
        let major = self.major;
        self.frames.retain(|f| {
            if f.id != *id.as_bytes() {
                return true;
            }
            match f.content(major) {
                Some(c) if c.len() >= 4 => decode_text(c[0], split_terminated(c[0], &c[4..]).0) != description,
                _ => true,
            }
        });
        if !value.is_empty() {
            let mut d = vec![encoding_byte(major)];
            let lang = language.as_bytes();
            d.extend_from_slice(if lang.len() == 3 && lang.is_ascii() { lang } else { b"eng" });
            d.extend(encode_text(major, description));
            d.extend(terminator(major));
            d.extend(encode_text(major, value));
            self.push(id, d);
        }
    }

    pub fn set_people(&mut self, people: &[(String, String)]) {
        for id in ["TIPL", "TMCL", "IPLS"] {
            self.remove(id);
        }
        if people.is_empty() {
            return;
        }
        let mut d = vec![encoding_byte(self.major)];
        for (i, part) in people.iter().flat_map(|(a, b)| [a, b]).enumerate() {
            if i > 0 {
                d.extend(terminator(self.major));
            }
            d.extend(encode_text(self.major, part));
        }
        let id = if self.major == 4 { "TIPL" } else { "IPLS" };
        self.push(id, d);
    }

    pub fn set_pictures(&mut self, pictures: &[Pic]) {
        self.remove("APIC");
        for p in pictures {
            let mut d = vec![encoding_byte(self.major)];
            d.extend(latin1(&p.mime));
            d.push(0);
            d.push(p.kind);
            d.extend(encode_text(self.major, &p.description));
            d.extend(terminator(self.major));
            d.extend_from_slice(&p.data);
            self.push("APIC", d);
        }
    }

    /// Finished bytes. If the old space is large enough it is filled exactly,
    /// otherwise `padding` empty bytes are added for later changes.
    pub fn to_bytes(&self, old_space: u64, padding: usize) -> Vec<u8> {
        if self.frames.is_empty() {
            return Vec::new();
        }
        let mut body = Vec::new();
        for f in &self.frames {
            body.extend_from_slice(&f.id);
            let n = f.data.len();
            body.extend_from_slice(&if self.major == 4 { to_synchsafe(n) } else { (n as u32).to_be_bytes() });
            body.extend_from_slice(&f.flags);
            body.extend_from_slice(&f.data);
        }
        let need = 10 + body.len();
        let space = if need as u64 <= old_space { old_space as usize } else { need + padding };
        let mut out = b"ID3".to_vec();
        out.extend_from_slice(&[self.major, 0, 0]);
        out.extend_from_slice(&to_synchsafe(space - 10));
        out.extend(body);
        out.resize(space, 0);
        out
    }
}

pub fn latin1(s: &str) -> Vec<u8> {
    s.chars().map(|c| if (c as u32) < 256 { c as u32 as u8 } else { b'?' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(major: u8) {
        let mut t = Tag::new(major);
        t.set_text("TPE1", "Björk – 東京");
        t.set_user("TXXX", "MOOD", "ruhig");
        t.set_user("WXXX", "", "https://example.org");
        t.set_language_text("COMM", "deu", "", "Grüße");
        t.set_people(&[("Produktion".into(), "Ä".into()), ("Mischung".into(), "B".into())]);
        t.set_pictures(&[Pic { kind: 3, mime: "image/png".into(), description: "Vorne".into(), data: vec![1, 0, 0, 2] }]);
        let bytes = t.to_bytes(0, 256);
        let r = parse(&bytes, bytes.len() as u64);
        assert_eq!(r.major, major);
        assert_eq!(r.text("TPE1").unwrap(), "Björk – 東京");
        assert_eq!(r.user("TXXX"), [("MOOD".to_string(), "ruhig".to_string())]);
        assert_eq!(r.user("WXXX")[0].1, "https://example.org");
        assert_eq!(r.language_texts("COMM"), [(String::new(), "Grüße".to_string())]);
        assert_eq!(r.people().len(), 2);
        assert_eq!(r.pictures()[0].data, [1, 0, 0, 2]);
        assert_eq!(r.pictures()[0].description, "Vorne");
    }

    #[test]
    fn both_versions_round_trip() {
        round_trip(3);
        round_trip(4);
    }

    #[test]
    fn unknown_frames_survive_and_space_is_reused() {
        let mut t = Tag::new(3);
        t.push("PRIV", vec![9, 8, 7]);
        t.set_text("TIT2", "Ein langer Titel");
        let first = t.to_bytes(0, 256);
        let mut r = parse(&first, first.len() as u64);
        r.set_text("TIT2", "Kurz");
        let second = r.to_bytes(first.len() as u64, 256);
        assert_eq!(first.len(), second.len());
        let again = parse(&second, second.len() as u64);
        assert!(again.frames.iter().any(|f| &f.id == b"PRIV" && f.data == [9, 8, 7]));
    }

    #[test]
    fn broken_tags_do_not_panic() {
        let mut t = Tag::new(4);
        t.set_text("TIT2", "abc");
        t.set_pictures(&[Pic { kind: 3, mime: "image/png".into(), description: String::new(), data: vec![1; 300] }]);
        let bytes = t.to_bytes(0, 10);
        for cut in 10..bytes.len() {
            let r = parse(&bytes[..cut], cut as u64);
            r.text("TIT2");
            r.pictures();
        }
        for i in 3..bytes.len() {
            let mut b = bytes.clone();
            b[i] ^= 0xff;
            let r = parse(&b, b.len() as u64);
            r.text("TIT2");
            r.user("TXXX");
            r.language_texts("COMM");
            r.pictures();
            r.people();
        }
    }
}
