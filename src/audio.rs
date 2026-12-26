//! Facts about the sound itself: length, bitrate, channels, encoder, checksum.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use lofty::ape::ApeFile;
use lofty::config::ParseOptions;
use lofty::file::AudioFile;
use lofty::flac::FlacFile;
use lofty::mp4::Mp4File;
use lofty::mpeg::{ChannelMode, MpegFile};
use lofty::musepack::{MpcFile, MpcProperties};
use lofty::ogg::{OpusFile, SpeexFile, VorbisFile};
use lofty::wavpack::WavPackFile;
use md5::{Digest, Md5};

use crate::id3v2;
use crate::tags::{Audio, Kind};
use crate::tail;

type Result<T> = std::result::Result<T, String>;

fn say<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn mode_name(channels: u32) -> String {
    match channels {
        0 => String::new(),
        1 => "Mono".into(),
        2 => "Stereo".into(),
        n => format!("{n} ch"),
    }
}

fn audio(d: Duration, bitrate: u32, samplerate: u32, channels: u32) -> Audio {
    Audio { bitrate, vbr: false, samplerate, mode: mode_name(channels), encoder: String::new(), ms: d.as_millis() as u64 }
}

pub fn inspect(path: &Path, kind: Kind) -> Result<Audio> {
    let mut f = File::open(path).map_err(say)?;
    let o = ParseOptions::new().read_tags(false);
    Ok(match kind {
        Kind::Mpeg => {
            let file = MpegFile::read_from(&mut f, o).map_err(say)?;
            let p = file.properties();
            let mut a = audio(p.duration(), p.audio_bitrate(), p.sample_rate(), p.channels() as u32);
            a.mode = match p.channel_mode() {
                ChannelMode::Stereo => "Stereo",
                ChannelMode::JointStereo => "Joint Stereo",
                ChannelMode::DualChannel => "Dual Channel",
                ChannelMode::SingleChannel => "Mono",
            }
            .into();
            (a.vbr, a.encoder) = mpeg_header(&mut f).map_err(say)?;
            a
        }
        Kind::Aac => aac(&mut f).map_err(say)?,
        Kind::Flac => {
            let file = FlacFile::read_from(&mut f, ParseOptions::new().read_cover_art(false)).map_err(say)?;
            let p = file.properties();
            let mut a = audio(p.duration(), p.audio_bitrate(), p.sample_rate(), p.channels() as u32);
            a.encoder = file.vorbis_comments().map(|c| c.vendor().to_string()).unwrap_or_default();
            a
        }
        Kind::Ape => {
            let file = ApeFile::read_from(&mut f, o).map_err(say)?;
            let p = file.properties();
            let mut a = audio(p.duration(), p.bitrate(), p.sample_rate(), p.channels() as u32);
            a.encoder = format!("Monkey's Audio {}.{:02}", p.version() / 1000, p.version() % 1000 / 10);
            a
        }
        Kind::Mpc => {
            let file = MpcFile::read_from(&mut f, o).map_err(say)?;
            let mut a = match file.properties() {
                MpcProperties::Sv8(p) => audio(p.duration(), p.average_bitrate(), p.sample_rate(), p.channels() as u32),
                MpcProperties::Sv7(p) => audio(p.duration(), p.average_bitrate(), p.sample_rate(), p.channels() as u32),
                MpcProperties::Sv4to6(p) => audio(p.duration(), p.average_bitrate(), p.sample_rate(), p.channels() as u32),
            };
            a.vbr = true;
            a
        }
        Kind::WavPack => {
            let file = WavPackFile::read_from(&mut f, o).map_err(say)?;
            let p = file.properties();
            audio(p.duration(), p.audio_bitrate(), p.sample_rate(), p.channels() as u32)
        }
        Kind::Vorbis => {
            let file = VorbisFile::read_from(&mut f, ParseOptions::new().read_cover_art(false)).map_err(say)?;
            let p = file.properties();
            let mut a = audio(p.duration(), p.audio_bitrate(), p.sample_rate(), p.channels() as u32);
            a.vbr = !(p.bitrate_min() == p.bitrate_max() && p.bitrate_max() > 0);
            a.encoder = file.vorbis_comments().vendor().to_string();
            a
        }
        Kind::Opus => {
            let file = OpusFile::read_from(&mut f, ParseOptions::new().read_cover_art(false)).map_err(say)?;
            let p = file.properties();
            let mut a = audio(p.duration(), p.audio_bitrate(), p.input_sample_rate(), p.channels() as u32);
            a.vbr = true;
            a.encoder = file.vorbis_comments().vendor().to_string();
            a
        }
        Kind::Speex => {
            let file = SpeexFile::read_from(&mut f, ParseOptions::new().read_cover_art(false)).map_err(say)?;
            let p = file.properties();
            let mut a = audio(p.duration(), p.audio_bitrate(), p.sample_rate(), p.channels() as u32);
            a.vbr = p.vbr();
            a.encoder = file.vorbis_comments().vendor().to_string();
            a
        }
        Kind::Mp4 => {
            let file = Mp4File::read_from(&mut f, o).map_err(say)?;
            let p = file.properties();
            audio(p.duration(), p.audio_bitrate().unwrap_or(0), p.sample_rate().unwrap_or(0), p.channels().unwrap_or(0) as u32)
        }
        Kind::OptimFrog => optimfrog(&mut f).map_err(say)?,
        Kind::TrueAudio => trueaudio(&mut f).map_err(say)?,
    })
}

/// Length and mean bitrate from the number of samples per channel and of bytes.
fn counted(samples: u64, rate: u32, channels: u32, bytes: u64) -> Audio {
    let ms = if rate > 0 { samples * 1000 / rate as u64 } else { 0 };
    let bitrate = (bytes * 8).checked_div(ms).unwrap_or(0) as u32;
    audio(Duration::from_millis(ms), bitrate, rate, channels)
}

fn header(f: &mut File, mark: &[u8]) -> std::io::Result<(Vec<u8>, u64)> {
    let start = id3v2::size_at_start(f)?;
    f.seek(SeekFrom::Start(start))?;
    let mut h = vec![0; 22];
    f.read_exact(&mut h)?;
    if !h.starts_with(mark) {
        return Err(std::io::Error::other("header not found"));
    }
    let size = f.metadata()?.len();
    Ok((h, size - start))
}

/// Counts the ADTS frames between the tags. lofty looks for the first frame inside the ID3 tag
/// if it is told not to read tags, and then sometimes reports no length at all.
fn aac(f: &mut File) -> std::io::Result<Audio> {
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    let start = id3v2::size_at_start(f)?;
    let end = tail::read(f)?.start;
    f.seek(SeekFrom::Start(start))?;
    let mut b = Vec::new();
    f.take(end.saturating_sub(start)).read_to_end(&mut b)?;
    // Length, blocks, rate and channels of the frame at this place.
    let frame = |p: usize| {
        let h = b.get(p..p + 7).filter(|h| h[0] == 0xff && h[1] & 0xf6 == 0xf0)?;
        let len = (h[3] as usize & 3) << 11 | (h[4] as usize) << 3 | h[5] as usize >> 5;
        let rate = *RATES.get((h[2] >> 2 & 15) as usize)?;
        (len >= 7).then_some((len, (h[6] & 3) as u64 + 1, rate, (h[2] as u32 & 1) << 2 | h[3] as u32 >> 6))
    };
    // A real frame is followed by another one or by the end.
    let real = |p: usize| frame(p).is_some_and(|x| p + x.0 >= b.len() || frame(p + x.0).is_some());
    let mut p = (0..b.len()).find(|&p| real(p)).ok_or_else(|| std::io::Error::other("no AAC frame found"))?;
    let (_, _, rate, channels) = frame(p).unwrap_or_default();
    let (mut blocks, mut bytes) = (0, 0);
    while p < b.len() {
        match frame(p) {
            Some((len, n, ..)) => {
                blocks += n;
                bytes += len as u64;
                p += len;
            }
            None => p += 1,
        }
    }
    Ok(counted(blocks * 1024, rate, if channels == 7 { 8 } else { channels }, bytes))
}

/// "OFR ", header size, sample count (48 bit), sample type, channels − 1, sample rate.
fn optimfrog(f: &mut File) -> std::io::Result<Audio> {
    let (h, bytes) = header(f, b"OFR ")?;
    let low = u32::from_le_bytes([h[8], h[9], h[10], h[11]]) as u64;
    let high = u16::from_le_bytes([h[12], h[13]]) as u64;
    let channels = h[15] as u32 + 1;
    let rate = u32::from_le_bytes([h[16], h[17], h[18], h[19]]);
    // The count covers all channels together.
    Ok(counted((high << 32 | low) / channels as u64, rate, channels, bytes))
}

/// "TTA1", format, channels, bits, sample rate, samples per channel.
fn trueaudio(f: &mut File) -> std::io::Result<Audio> {
    let (h, bytes) = header(f, b"TTA")?;
    let channels = u16::from_le_bytes([h[6], h[7]]) as u32;
    let rate = u32::from_le_bytes([h[10], h[11], h[12], h[13]]);
    let samples = u32::from_le_bytes([h[14], h[15], h[16], h[17]]) as u64;
    Ok(counted(samples, rate, channels, bytes))
}

/// Looks into the first MPEG frame for the info block that tells variable bitrate and encoder.
fn mpeg_header(f: &mut File) -> std::io::Result<(bool, String)> {
    let start = id3v2::size_at_start(f)?;
    f.seek(SeekFrom::Start(start))?;
    let mut b = Vec::new();
    f.take(64 * 1024).read_to_end(&mut b)?;
    let Some(p) = b.windows(4).position(|w| {
        w[0] == 0xff && w[1] & 0xe0 == 0xe0 && w[1] >> 1 & 3 == 1 && w[1] >> 3 & 3 != 1 && !matches!(w[2] >> 4, 0 | 15) && w[2] >> 2 & 3 != 3
    }) else {
        return Ok((false, String::new()));
    };
    let first = b[p + 1] >> 3 & 3 == 3;
    let mono = b[p + 3] >> 6 == 3;
    let side = match (first, mono) {
        (true, false) => 32,
        (true, true) | (false, false) => 17,
        (false, true) => 9,
    };
    if b.get(p + 36..p + 40) == Some(b"VBRI") {
        return Ok((true, "FhG".into()));
    }
    let x = p + 4 + side;
    let vbr = match b.get(x..x + 4) {
        Some(b"Xing") => true,
        Some(b"Info") => false,
        _ => return Ok((false, String::new())),
    };
    let flags = b.get(x + 7).copied().unwrap_or(0);
    let lame = x + 8 + 4 * (flags & 1) as usize + 4 * (flags >> 1 & 1) as usize + 100 * (flags >> 2 & 1) as usize + 4 * (flags >> 3 & 1) as usize;
    let encoder = b
        .get(lame..lame + 9)
        .filter(|e| e[0].is_ascii_alphabetic())
        .map(|e| e.iter().take_while(|c| c.is_ascii_graphic() || **c == b' ').map(|&c| c as char).collect::<String>())
        .unwrap_or_default();
    Ok((vbr, encoder.trim().to_string()))
}

/// Checksum of the sound without its tags; equal for two files that differ only in tags.
pub fn checksum(path: &Path) -> Result<String> {
    let mut f = File::open(path).map_err(say)?;
    let size = f.metadata().map_err(say)?.len();
    let mut hash = Md5::new();
    let mut feed = |f: &mut File, from: u64, len: u64| -> std::io::Result<()> {
        f.seek(SeekFrom::Start(from))?;
        let mut part = f.take(len);
        let mut b = vec![0; 1 << 16];
        loop {
            let n = part.read(&mut b)?;
            if n == 0 {
                return Ok(());
            }
            hash.update(&b[..n]);
        }
    };
    let ranges = audio_ranges(&mut f, size).map_err(say)?;
    for (from, len) in ranges {
        feed(&mut f, from, len).map_err(say)?;
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Start and length of the parts of a file that hold sound.
pub fn ranges(path: &Path) -> Result<Vec<(u64, u64)>> {
    let mut f = File::open(path).map_err(say)?;
    let size = f.metadata().map_err(say)?.len();
    audio_ranges(&mut f, size).map_err(say)
}

/// Whether both files hold the same sound and a player finds it in the same way.
pub fn same_sound(a: &Path, b: &Path) -> Result<bool> {
    if checksum(a)? != checksum(b)? {
        return Ok(false);
    }
    // In MP4, lists outside the sound say where every piece of it starts.
    if chunk_places(a).map_err(say)? != chunk_places(b).map_err(say)? {
        return Ok(false);
    }
    if code_books(a).map_err(say)? != code_books(b).map_err(say)? {
        return Ok(false);
    }
    let facts = |p: &Path| Kind::of(p).and_then(|k| inspect(p, k).ok()).map(|a| (a.ms, a.samplerate));
    Ok(facts(a) == facts(b))
}

/// The places noted in the lists of an MP4 file, each counted from the start of its sound block.
/// Empty for all other files.
fn chunk_places(path: &Path) -> std::io::Result<Vec<(usize, i64)>> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut mark = [0; 8];
    if size < 8 || f.read_exact(&mut mark).is_err() || &mark[4..] != b"ftyp" {
        return Ok(Vec::new());
    }
    let sound = audio_ranges(&mut f, size)?;
    let mut places = Vec::new();
    // Parts still to look into.
    let mut open = vec![(0, size)];
    while let Some((mut pos, end)) = open.pop() {
        while pos + 8 <= end {
            let mut h = [0; 16];
            f.seek(SeekFrom::Start(pos))?;
            f.read_exact(&mut h[..8])?;
            let mut len = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
            let mut head = 8;
            if len == 1 {
                f.read_exact(&mut h[8..])?;
                len = u64::from_be_bytes(h[8..].try_into().unwrap_or_default());
                head = 16;
            } else if len == 0 {
                len = end - pos;
            }
            if len < head || len > end - pos {
                break;
            }
            let name = [h[4], h[5], h[6], h[7]];
            if matches!(&name, b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"moof" | b"traf") {
                open.push((pos + head, pos + len));
            } else if matches!(&name, b"stco" | b"co64" | b"tfhd") {
                let mut b = vec![0; (len - head) as usize];
                f.read_exact(&mut b)?;
                let list = b.get(8..).unwrap_or_default();
                match &name {
                    b"stco" => places.extend(list.as_chunks().0.iter().map(|c| u32::from_be_bytes(*c) as u64)),
                    b"co64" => places.extend(list.as_chunks().0.iter().map(|c| u64::from_be_bytes(*c))),
                    // Only with this switch the fragment notes a place of its own.
                    _ if b.get(3).is_some_and(|x| x & 1 != 0) => places.extend(list.first_chunk().map(|c| u64::from_be_bytes(*c))),
                    _ => {}
                }
            }
            pos += len;
        }
    }
    let from_block = |p: u64| {
        let i = sound.iter().position(|(from, len)| p < from + len).unwrap_or(sound.len());
        (i, p as i64 - sound.get(i).map_or(0, |s| s.0 as i64))
    };
    Ok(places.into_iter().map(from_block).collect())
}

/// Start and length of a part of a file.
type Part = (u64, u64);

/// The packets in front of the sound, and where the sound is in an Ogg file. Page numbers and
/// sums change with the tags, so only the content of the pages counts.
fn ogg(f: &mut File, mut pos: u64) -> std::io::Result<(Vec<Vec<u8>>, Vec<Part>)> {
    let (mut packets, mut open, mut sound) = (Vec::new(), Vec::new(), Vec::new());
    // Facts, tags and, only for Vorbis, code books. Speex tells how many more there are.
    let mut wanted = 2;
    let mut h = [0; 27];
    while f.seek(SeekFrom::Start(pos)).is_ok() && f.read_exact(&mut h).is_ok() && &h[..4] == b"OggS" {
        let mut segments = vec![0; h[26] as usize];
        f.read_exact(&mut segments)?;
        let len: u64 = segments.iter().map(|&s| s as u64).sum();
        let body = pos + 27 + segments.len() as u64;
        if packets.len() < wanted {
            for s in segments {
                let mut b = vec![0; s as usize];
                f.read_exact(&mut b)?;
                open.extend(b);
                if s < 255 {
                    if packets.is_empty() {
                        if open.starts_with(b"\x01vorbis") {
                            wanted = 3;
                        } else if let (true, Some(n)) = (open.starts_with(b"Speex   "), open.get(68..72)) {
                            wanted += n[0] as usize;
                        }
                    }
                    packets.push(std::mem::take(&mut open));
                }
            }
        } else {
            sound.push((body, len));
        }
        pos = body + len;
    }
    Ok((packets, sound))
}

/// What a decoder needs before the sound of an Ogg file, without the tags. Empty for all other files.
fn code_books(path: &Path) -> std::io::Result<Vec<Vec<u8>>> {
    let mut f = File::open(path)?;
    let start = id3v2::size_at_start(&mut f)?;
    let mut packets = ogg(&mut f, start)?.0;
    if packets.len() > 1 {
        packets.remove(1);
    }
    Ok(packets)
}

/// The parts of a file that hold sound.
fn audio_ranges(f: &mut File, size: u64) -> std::io::Result<Vec<(u64, u64)>> {
    let front = id3v2::size_at_start(f)?;
    f.seek(SeekFrom::Start(front))?;
    let mut mark = [0; 8];
    let n = f.read(&mut mark)?;
    if n >= 4 && &mark[..4] == b"fLaC" {
        let mut pos = front + 4;
        loop {
            let mut h = [0; 4];
            f.seek(SeekFrom::Start(pos))?;
            f.read_exact(&mut h)?;
            pos += 4 + u32::from_be_bytes([0, h[1], h[2], h[3]]) as u64;
            if h[0] & 0x80 != 0 {
                return Ok(vec![(pos, size.saturating_sub(pos))]);
            }
        }
    }
    if n >= 4 && &mark[..4] == b"OggS" {
        return Ok(ogg(f, front)?.1);
    }
    if n == 8 && &mark[4..] == b"ftyp" {
        let mut out = Vec::new();
        let mut pos = 0;
        while pos + 8 <= size {
            let mut h = [0; 16];
            f.seek(SeekFrom::Start(pos))?;
            f.read_exact(&mut h[..8])?;
            let mut len = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
            let mut head = 8;
            if len == 1 {
                f.read_exact(&mut h[8..])?;
                len = u64::from_be_bytes(h[8..].try_into().unwrap_or_default());
                head = 16;
            } else if len == 0 {
                len = size - pos;
            }
            if len < head {
                break;
            }
            if &h[4..8] == b"mdat" {
                out.push((pos + head, len - head));
            }
            pos += len;
        }
        return Ok(out);
    }
    let end = tail::read(f)?.start;
    Ok(vec![(front, end.saturating_sub(front))])
}
