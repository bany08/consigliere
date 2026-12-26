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
    (b"POP", b"POPM"), (b"GEO", b"GEOB"), (b"BUF", b"RBUF"), (b"CRA", b"AENC"), (b"ETC", b"ETCO"),
    (b"EQU", b"EQUA"), (b"MCI", b"MCDI"), (b"MLL", b"MLLT"), (b"REV", b"RVRB"), (b"RVA", b"RVAD"),
    (b"SLT", b"SYLT"), (b"STC", b"SYTC"), (b"TDY", b"TDLY"), (b"TFT", b"TFLT"), (b"TRD", b"TRDA"),
    (b"TSI", b"TSIZ"), (b"PCS", b"PCST"), (b"TCT", b"TCAT"), (b"TDS", b"TDES"), (b"TID", b"TGID"),
    (b"TKW", b"TKWD"), (b"WFD", b"WFED"), (b"GP1", b"GRP1"), (b"MVN", b"MVNM"), (b"MVI", b"MVIN"),
];

/// Owner of the private frames that hold what version 2.3 has no place for.
const OLD_FRAME: &str = "ID3v2.2/";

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
            let known = V22.iter().find(|(old, _)| **old == id);
            if &id == b"PIC" && data.len() > 5 {
                let mime: &[u8] = if &data[1..4] == b"PNG" { b"image/png\0" } else { b"image/jpeg\0" };
                let mut apic = vec![data[0]];
                apic.extend_from_slice(mime);
                apic.extend_from_slice(&data[4..]);
                tag.frames.push(Frame { id: *b"APIC", flags: [0; 2], data: apic });
            } else if let Some((_, new)) = known {
                tag.frames.push(Frame { id: **new, flags: [0; 2], data: data.to_vec() });
            } else {
                let mut kept = format!("{OLD_FRAME}{}\0", String::from_utf8_lossy(&id)).into_bytes();
                kept.extend_from_slice(data);
                tag.frames.push(Frame { id: *b"PRIV", flags: [0; 2], data: kept });
            }
        }
        return tag;
    }
    tag.frames = parse_frames(&body, pos, version).0;
    tag
}

/// The name of the frame at this place. iTunes wrote some names of version 2.2 into newer tags.
fn frame_id(b: &[u8]) -> Option<[u8; 4]> {
    if valid_id(&b[..4]) {
        return b[..4].try_into().ok();
    }
    let old = valid_id(&b[..3]) && matches!(b[3], 0 | b' ');
    V22.iter().find(|(o, _)| old && o[..] == b[..3]).map(|(_, new)| **new)
}

/// Frames of version 2.3 or 2.4 from `pos` on, and where they end.
fn parse_frames(body: &[u8], mut pos: usize, version: u8) -> (Vec<Frame>, usize) {
    let mut frames = Vec::new();
    while pos + 10 <= body.len() {
        let Some(id) = frame_id(&body[pos..]) else { break };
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
        let mut flags = [body[pos + 8], body[pos + 9]];
        let start = pos + 10;
        if start + size > body.len() {
            break;
        }
        pos = start + size;
        let mut data = body[start..pos].to_vec();
        if version == 4 && flags[1] & 0x02 != 0 {
            data = undo_unsync(&data);
            flags[1] &= !0x02;
            // The length in front counts the bytes without this protection and stays valid.
        }
        frames.push(Frame { id, flags, data });
    }
    (frames, pos)
}

fn frame_bytes(frames: &[Frame], major: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for f in frames {
        out.extend_from_slice(&f.id);
        let n = f.data.len();
        out.extend_from_slice(&if major == 4 { to_synchsafe(n) } else { (n as u32).to_be_bytes() });
        out.extend_from_slice(&f.flags);
        out.extend_from_slice(&f.data);
    }
    out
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

    /// The same frame for a tag of the other version; `None` if its content cannot be carried over.
    fn in_version(&self, from: u8, to: u8) -> Option<Frame> {
        let content = recode(&self.id, self.content(from)?, from, to)?;
        // The marks for "read only" and so on moved by one bit, the one for groups changed its place.
        let grouped = self.flags[1] & if from == 4 { 0x40 } else { 0x20 } != 0;
        let mut data: Vec<u8> = self.data.first().copied().filter(|_| grouped).into_iter().collect();
        data.extend(content);
        let first = if to == 3 { self.flags[0] << 1 & 0xe0 } else { self.flags[0] >> 1 & 0x70 };
        Some(Frame { id: self.id, flags: [first, if grouped { if to == 4 { 0x40 } else { 0x20 } } else { 0 }], data })
    }
}

/// Content of a frame with its texts in the encoding of the other version (2.3 UTF-16, 2.4 UTF-8).
/// Frames without text, and those this program does not know, stay byte for byte.
fn recode(id: &[u8; 4], c: &[u8], from: u8, to: u8) -> Option<Vec<u8>> {
    if matches!(id, b"CHAP" | b"CTOC") {
        return recode_chapter(id, c, from, to);
    }
    let has_text = id[0] == b'T' || matches!(id, b"WXXX" | b"COMM" | b"USLT" | b"APIC" | b"GEOB" | b"SYLT" | b"USER" | b"OWNE" | b"COMR");
    let enc = c.first().copied().unwrap_or(0);
    if !has_text || matches!(enc, 0 | 4..) || enc == encoding_byte(to) {
        return Some(c.to_vec());
    }
    let mut out = vec![encoding_byte(to)];
    let text = |b: &[u8]| encode_text(to, &decode_text(enc, b));
    let end = terminator(to);
    // Bytes in front of the first text: language, or type of the content.
    let front = match id {
        b"COMM" | b"USLT" | b"USER" => 3,
        b"SYLT" => 5,
        b"OWNE" | b"COMR" => return if to == 4 { Some(c.to_vec()) } else { None },
        _ => 0,
    };
    out.extend_from_slice(c.get(1..1 + front)?);
    let mut rest = &c[1 + front..];
    let next = |rest: &mut &[u8]| {
        let (a, b) = split_terminated(enc, rest);
        *rest = b;
        text(a)
    };
    match id {
        b"TXXX" | b"COMM" | b"USLT" => {
            out.extend(next(&mut rest));
            out.extend(end);
            out.extend(text(rest));
        }
        b"WXXX" => {
            out.extend(next(&mut rest));
            out.extend(end);
            out.extend_from_slice(rest);
        }
        b"APIC" | b"GEOB" => {
            let mime = rest.iter().position(|&b| b == 0)? + 1;
            let head = mime + usize::from(id == b"APIC");
            out.extend_from_slice(rest.get(..head)?);
            rest = &rest[head..];
            for _ in 0..if id == b"GEOB" { 2 } else { 1 } {
                out.extend(next(&mut rest));
                out.extend(end);
            }
            out.extend_from_slice(rest);
        }
        b"SYLT" => {
            out.extend(next(&mut rest));
            out.extend(end);
            while !rest.is_empty() {
                out.extend(next(&mut rest));
                out.extend(end);
                out.extend_from_slice(rest.get(..4)?);
                rest = &rest[4..];
            }
        }
        b"USER" => out.extend(text(rest)),
        _ => {
            let whole = decode_text(enc, rest);
            let whole = whole.trim_end_matches('\0');
            // Version 2.3 knows only one value per frame, and genre numbers in brackets.
            let value = if to == 4 { whole.to_string() } else { whole.split('\0').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("; ") };
            let number = id == b"TCON" && to == 3 && !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
            out.extend(encode_text(to, &if number { format!("({value})") } else { value }));
        }
    }
    Some(out)
}

/// Chapters hold frames of their own.
fn recode_chapter(id: &[u8; 4], c: &[u8], from: u8, to: u8) -> Option<Vec<u8>> {
    let name = |p: usize| c.get(p..)?.iter().position(|&b| b == 0).map(|n| p + n + 1);
    let mut head = name(0)?;
    if id == b"CHAP" {
        head += 16;
    } else {
        let count = *c.get(head + 1)?;
        head += 2;
        for _ in 0..count {
            head = name(head)?;
        }
    }
    let inner = c.get(head..)?;
    let (frames, end) = parse_frames(inner, 0, from);
    if inner[end..].iter().any(|&b| b != 0) {
        return None;
    }
    let frames: Vec<Frame> = frames.iter().map(|f| f.in_version(from, to)).collect::<Option<_>>()?;
    let mut out = c[..head].to_vec();
    out.extend(frame_bytes(&frames, to));
    Some(out)
}

fn digits(b: &[u8]) -> bool {
    b.iter().all(u8::is_ascii_digit)
}

/// Splits "1987-05-31T20:15" into year, "3105" and "2015". `None` for everything else;
/// day and time are empty if they are not given.
fn split_date(value: &str) -> Option<(&str, String, String)> {
    let b = value.as_bytes();
    let day = b.len() >= 10 && b[4] == b'-' && b[7] == b'-' && digits(&b[5..7]) && digits(&b[8..10]);
    let time = b.len() == 16 && matches!(b[10], b'T' | b' ') && b[13] == b':' && digits(&b[11..13]) && digits(&b[14..16]);
    if b.len() < 4 || !digits(&b[..4]) || !(b.len() == 4 || day && (b.len() == 10 || time)) {
        return None;
    }
    let part = |on: bool, a: usize, z: usize| if on { format!("{}{}", &value[a..a + 2], &value[z..z + 2]) } else { String::new() };
    Some((&value[..4], part(day, 8, 5), part(time, 11, 14)))
}

/// The year a date starts with.
pub fn year_of(value: &str) -> Option<&str> {
    value.get(..4).filter(|y| digits(y.as_bytes()))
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

    /// The whole tag in the other version, with everything in it. `None` if that is not possible
    /// without loss, as with packed or encrypted frames.
    pub fn in_version(&self, major: u8) -> Option<Tag> {
        if self.major == major {
            return Some(self.clone());
        }
        // Dates and people are kept in different frames.
        let (moved, rest): (Vec<Frame>, Vec<Frame>) = self.frames.iter().cloned().partition(|f| {
            matches!(&f.id, b"TDRC" | b"TDOR" | b"TIPL" | b"TMCL" | b"IPLS" | b"TYER" | b"TDAT" | b"TIME" | b"TORY")
        });
        if moved.iter().any(|f| f.content(self.major).is_none()) {
            return None;
        }
        let frames = rest.iter().map(|f| f.in_version(self.major, major)).collect::<Option<_>>()?;
        let mut out = Tag { major, frames, total: self.total };
        let two = |id: &str| self.text(id).filter(|t| t.len() == 4 && digits(t.as_bytes())).map(|t| (t[..2].to_string(), t[2..].to_string()));
        let recorded = self.text("TDRC").or_else(|| {
            let mut date = self.text("TYER")?;
            if let (4, Some((day, month))) = (date.len(), two("TDAT")) {
                date += &format!("-{month}-{day}");
                if let Some((hour, minute)) = two("TIME") {
                    date += &format!("T{hour}:{minute}");
                }
            }
            Some(date)
        });
        if let Some(d) = recorded {
            out.set_date(&d);
        }
        if let Some(d) = self.text("TDOR").or_else(|| self.text("TORY")) {
            out.set_original_date(&d);
        }
        out.set_people(&self.people());
        Some(out)
    }

    /// Date of the recording. Version 2.3 keeps year, day and time in three frames; what does not
    /// fit there is stored the new way in addition.
    pub fn set_date(&mut self, value: &str) {
        for id in ["TDRC", "TYER", "TDAT", "TIME"] {
            self.remove(id);
        }
        if self.major == 4 {
            return self.set_text("TDRC", value);
        }
        match split_date(value) {
            Some((year, day, time)) => {
                self.set_text("TYER", year);
                self.set_text("TDAT", &day);
                self.set_text("TIME", &time);
            }
            None => {
                self.set_text("TYER", year_of(value).unwrap_or(value));
                if year_of(value).is_some() {
                    self.set_text("TDRC", value);
                }
            }
        }
    }

    /// Year of the first release, in version 2.4 also a full date.
    pub fn set_original_date(&mut self, value: &str) {
        self.remove("TDOR");
        self.remove("TORY");
        if self.major == 4 {
            return self.set_text("TDOR", value);
        }
        let year = year_of(value).unwrap_or(value);
        self.set_text("TORY", year);
        if year != value {
            self.set_text("TDOR", value);
        }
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
        self.add_pictures(pictures);
    }

    pub fn add_pictures(&mut self, pictures: &[Pic]) {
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
        let body = frame_bytes(&self.frames, self.major);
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
    fn nothing_is_lost_between_versions() {
        let mut t = Tag::new(4);
        t.set_text("TPE1", "Björk\0東京");
        t.set_text("TCON", "17");
        t.set_date("1987-05-31T20:15");
        t.set_original_date("1986-11");
        t.set_user("TXXX", "REPLAYGAIN_TRACK_GAIN", "-7.10 dB");
        t.set_user("WXXX", "Seite", "https://example.org");
        t.set_language_text("COMM", "deu", "Ä", "Grüße");
        t.set_people(&[("Mischung".into(), "B".into())]);
        t.set_pictures(&[Pic { kind: 3, mime: "image/png".into(), description: "Vorne ä".into(), data: vec![1, 0, 0, 2] }]);
        t.push("PRIV", vec![9, 0, 7]);
        t.push("ZZZZ", vec![3, 255, 0]);
        t.push("GEOB", [&b"\x03text/plain\0"[..], "ä.txt\0Datei\0".as_bytes(), &[5, 0, 6]].concat());
        t.push("SYLT", [&b"\x03deu\x02\x01"[..], "Wörter\0La\0".as_bytes(), &[0, 0, 1, 0], b"Lu\0", &[0, 0, 2, 0]].concat());
        let inner = frame_bytes(&[Frame { id: *b"TIT2", flags: [0; 2], data: "\u{3}Kapitel ü".repeat(9).into_bytes() }], 4);
        t.push("CHAP", [&b"eins\0"[..], &[0; 16], &inner].concat());
        t.frames.push(Frame { id: *b"TKEY", flags: [0x10, 0x41], data: [&[7u8, 0, 0, 0, 3, 3][..], b"Am"].concat() });

        let old = t.in_version(3).unwrap();
        let bytes = old.to_bytes(0, 64);
        let old = parse(&bytes, bytes.len() as u64);
        assert_eq!(old.major, 3);
        assert_eq!(["TYER", "TDAT", "TIME", "TORY", "TDOR", "TCON", "TKEY"].map(|id| old.text(id).unwrap()), ["1987", "3105", "2015", "1986", "1986-11", "(17)", "Am"]);
        assert_eq!(old.text("TDRC"), None);
        assert_eq!(old.frames.iter().find(|f| &f.id == b"TKEY").map(|f| (f.flags, f.data[0])), Some(([0x20, 0x20], 7)));
        for f in &old.frames {
            // No text may be left in an encoding version 2.3 does not know.
            assert!(!f.id.starts_with(b"T") || f.content(3).unwrap()[0] <= 1);
        }
        let back = old.in_version(4).unwrap();
        for r in [&old, &back] {
            assert_eq!(r.text("TPE1").unwrap(), "Björk; 東京");
            assert_eq!(r.user("TXXX"), [("REPLAYGAIN_TRACK_GAIN".to_string(), "-7.10 dB".to_string())]);
            assert_eq!(r.user("WXXX"), t.user("WXXX"));
            assert_eq!(r.language_texts("COMM"), [("Ä".to_string(), "Grüße".to_string())]);
            assert_eq!((r.people(), r.pictures()), (t.people(), t.pictures()));
        }
        assert_eq!((back.text("TDRC"), back.text("TDOR")), (t.text("TDRC"), t.text("TDOR")));
        for id in [b"PRIV", b"ZZZZ", b"GEOB", b"SYLT", b"CHAP"] {
            let find = |t: &Tag| t.frames.iter().find(|f| &f.id == id).unwrap().data.clone();
            assert_eq!(find(&back), find(&t), "{}", String::from_utf8_lossy(id));
        }
        // A packed frame cannot be read here, so such a tag keeps its version.
        t.frames.push(Frame { id: *b"TIT3", flags: [0, 0x09], data: vec![0, 0, 0, 9, 1, 2, 3] });
        assert!(t.in_version(3).is_none());
    }

    #[test]
    fn old_tags_keep_frames_without_a_new_name() {
        let mut body = b"TT2\0\0\x04\0Abc".to_vec();
        body.extend(b"XYZ\0\0\x02\x08\x09");
        let mut raw = b"ID3\x02\0\0".to_vec();
        raw.extend(to_synchsafe(body.len()));
        raw.extend(&body);
        let t = parse(&raw, raw.len() as u64);
        assert_eq!(t.text("TIT2").unwrap(), "Abc");
        assert!(t.frames.iter().any(|f| &f.id == b"PRIV" && f.data == b"ID3v2.2/XYZ\0\x08\x09"));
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
            r.in_version(3);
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
            r.in_version(7 - r.major);
        }
    }
}
