//! Converting music with the encoders installed on the computer.
//! ffmpeg reads every source format; LAME, oggenc and mpcenc write the result.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::tags::{self, Changes, WriteSettings};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Tool {
    Lame,
    Oggenc,
    Mpcenc,
    Wav,
}

impl Tool {
    pub fn program(self) -> &'static str {
        match self {
            Tool::Lame => "lame",
            Tool::Oggenc => "oggenc",
            Tool::Mpcenc => "mpcenc",
            Tool::Wav => "ffmpeg",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Lame => "MP3 (LAME)",
            Tool::Oggenc => "Ogg Vorbis (oggenc)",
            Tool::Mpcenc => "Musepack (mpcenc)",
            Tool::Wav => tr("WAV (entpacken)", "WAV (decode)"),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Tool::Lame => "mp3",
            Tool::Oggenc => "ogg",
            Tool::Mpcenc => "mpc",
            Tool::Wav => "wav",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub tool: Tool,
    /// Options for the encoder, separated by spaces.
    pub options: String,
}

pub fn presets() -> Vec<Preset> {
    let p = |name: &str, tool, options: &str| Preset { name: name.into(), tool, options: options.into() };
    vec![
        p("MP3 – Standard (variabel)", Tool::Lame, "--preset standard"),
        p("MP3 – Extrem (variabel)", Tool::Lame, "--preset extreme"),
        p("MP3 – Höchste Qualität (320 fest)", Tool::Lame, "--preset insane"),
        p("MP3 – 192 kbit/s fest", Tool::Lame, "--cbr -b 192"),
        p("MP3 – 192 kbit/s im Mittel", Tool::Lame, "--abr 192"),
        p("Ogg Vorbis – Qualität 6", Tool::Oggenc, "-q 6"),
        p("Ogg Vorbis – 160 kbit/s im Mittel", Tool::Oggenc, "-b 160"),
        p("Musepack – Standard", Tool::Mpcenc, "--standard"),
        p("Musepack – Extrem", Tool::Mpcenc, "--extreme"),
        p("Musepack – Höchste Qualität", Tool::Mpcenc, "--insane"),
        p("WAV – unkomprimiert", Tool::Wav, ""),
    ]
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum SourceAfter {
    /// Into the trash.
    Delete,
    PrefixBitrate,
    SuffixBitrate,
    Leave,
}

/// Looks for a program in the search path without starting it.
pub fn installed(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).any(|d| d.join(program).is_file() || (cfg!(windows) && d.join(format!("{program}.exe")).is_file()))
}

/// Programs that are missing for this tool.
pub fn missing(tool: Tool) -> Vec<&'static str> {
    let mut need = vec!["ffmpeg"];
    if tool != Tool::Wav {
        need.push(tool.program());
    }
    need.retain(|p| !installed(p));
    need
}

/// Temporary file that disappears again, whatever happens.
pub struct Temp(pub PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A helper program. Windows would otherwise open a black text window for each of them.
#[allow(unused_mut)]
pub fn command(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

pub fn run(c: &mut Command) -> Result<()> {
    let out = c.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    Err(text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("error").trim().to_string())
}

/// Turns a WAV file into the wanted format.
pub fn encode(preset: &Preset, wav: &Path, to: &Path) -> Result<()> {
    let options = preset.options.split_whitespace();
    match preset.tool {
        Tool::Lame => run(command("lame").arg("--quiet").args(options).arg(wav).arg(to)),
        Tool::Oggenc => run(command("oggenc").arg("-Q").args(options).arg("-o").arg(to).arg(wav)),
        Tool::Mpcenc => run(command("mpcenc").args(["--silent", "--overwrite"]).args(options).arg(wav).arg(to)),
        Tool::Wav => std::fs::rename(wav, to).map_err(|e| e.to_string()),
    }
}

/// A path that does not exist yet: "name.ext", otherwise "name (2).ext" and so on.
pub fn free_name(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let mut target = folder.join(format!("{name}.{extension}"));
    let mut n = 2;
    while target.exists() {
        target = folder.join(format!("{name} ({n}).{extension}"));
        n += 1;
    }
    target
}

/// Converts one file and returns the new path.
pub fn convert(source: &Path, preset: &Preset, folder: Option<&Path>, after: SourceAfter, ws: &WriteSettings) -> Result<PathBuf> {
    let folder = folder.or(source.parent()).unwrap_or(Path::new("."));
    let name = crate::vars::stem(source);
    let data = tags::read(source)?;
    let id = format!(".consigliere-{}-{name}", std::process::id());
    let wav = Temp(folder.join(format!("{id}.wav")));
    let half = Temp(folder.join(format!("{id}.{}.part", preset.tool.extension())));

    run(command("ffmpeg").args(["-v", "error", "-y", "-i"]).arg(source).args(["-map", "0:a:0", "-map_metadata", "-1", "-f", "wav"]).arg(&wav.0))?;
    encode(preset, &wav.0, &half.0)?;

    // The source is moved out of the way first, so an MP3 can be made from an MP3.
    let mut kept = source.to_path_buf();
    if after != SourceAfter::Leave {
        let ext = source.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let new = match after {
            SourceAfter::PrefixBitrate => format!("{} - {name}.{ext}", data.audio.bitrate),
            _ => format!("{name} - {}.{ext}", data.audio.bitrate),
        };
        kept = source.with_file_name(new);
        crate::files::rename(source, &kept)?;
    }
    let target = free_name(folder, &name, preset.tool.extension());
    let finished = std::fs::rename(&half.0, &target).map_err(|e| e.to_string()).and_then(|_| {
        if preset.tool == Tool::Wav {
            return Ok(());
        }
        let changes = Changes {
            fields: data.values.iter().cloned().enumerate().filter(|(_, v)| !v.is_empty()).collect(),
            user: data.user.clone(),
            pictures: if data.pictures > 0 { Some(tags::read_pictures(&kept)?) } else { None },
        };
        tags::write(&target, &changes, ws)
    });
    if let Err(e) = finished {
        if kept != source {
            let _ = crate::files::rename(&kept, source);
        }
        return Err(e);
    }
    if after == SourceAfter::Delete {
        crate::files::trash(&kept)?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields;

    #[test]
    fn flac_becomes_mp3_and_ogg_with_tags() {
        let dir = std::env::temp_dir().join(format!("consigliere-convert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.flac");
        let made = Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=1", "-ac", "2"]).arg(&src).status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("not tested, ffmpeg is missing");
            return;
        }
        let ws = WriteSettings::default();
        tags::write(&src, &Changes { fields: vec![(fields::TITLE, "Größe".into())], ..Default::default() }, &ws).unwrap();
        for p in [&presets()[0], &presets()[5], &presets()[10]] {
            if !missing(p.tool).is_empty() {
                eprintln!("not tested, missing: {:?}", missing(p.tool));
                continue;
            }
            let new = convert(&src, p, None, SourceAfter::Leave, &ws).unwrap();
            assert!(new.metadata().unwrap().len() > 1000, "{}", new.display());
            if p.tool != Tool::Wav {
                let d = tags::read(&new).unwrap();
                assert_eq!(d.values[fields::TITLE], "Größe");
                assert!(d.audio.vbr, "{:?}", d.audio);
            }
        }
        let renamed = convert(&dir.join("a.mp3"), &presets()[3], None, SourceAfter::SuffixBitrate, &ws).unwrap();
        assert_eq!(renamed, dir.join("a.mp3"));
        let left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left.len(), 5, "{left:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
