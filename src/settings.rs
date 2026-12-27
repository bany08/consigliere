//! Everything the program remembers between two starts.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::convert::{self, SourceAfter};
use crate::fields;
use crate::filter;
use crate::i18n::tr;
use crate::tags::{Id3Version, WriteSettings};
use crate::text::{Case, CaseRules, IllegalRules, PadRules, SplitRules, Step, Task};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Column {
    Skip,
    Name,
    Result,
    NewName,
    Field(usize),
    Pictures,
    Bitrate,
    Vbr,
    Samplerate,
    Mode,
    Encoder,
    Duration,
    Size,
    TagSize,
    Tags,
    /// Verdict on artist, title and year.
    Check,
}

impl Column {
    pub fn title(&self) -> &'static str {
        match self {
            Column::Skip => tr("Aus", "Skip"),
            Column::Name => tr("Dateiname", "Filename"),
            Column::Result => tr("Ergebnis", "Result"),
            Column::NewName => tr("Umbenannt", "If renamed"),
            Column::Field(i) => fields::FIELDS[*i].name(),
            Column::Pictures => tr("Bilder", "Pictures"),
            Column::Bitrate => "Bitrate",
            Column::Vbr => "VBR",
            Column::Samplerate => tr("Abtastrate", "Sample rate"),
            Column::Mode => tr("Kanäle", "Channel mode"),
            Column::Encoder => "Encoder",
            Column::Duration => tr("Dauer", "Duration"),
            Column::Size => tr("Dateigröße", "File size"),
            Column::TagSize => tr("Tag-Größe", "Tag size"),
            Column::Tags => "Tags",
            Column::Check => tr("Prüfung", "Check"),
        }
    }

    pub fn width(&self) -> f32 {
        match self {
            Column::Skip | Column::Vbr => 34.0,
            Column::Name => 170.0,
            Column::NewName => 150.0,
            Column::Result => 62.0,
            Column::Field(fields::TRACK | fields::DISC | fields::YEAR) => 46.0,
            Column::Field(_) => 96.0,
            Column::Pictures | Column::Bitrate | Column::Duration => 52.0,
            _ => 78.0,
        }
    }

    pub fn all() -> Vec<Column> {
        let mut v = vec![Column::Skip, Column::Name, Column::Result, Column::NewName];
        let order = [
            fields::TRACK, fields::ARTIST, fields::TITLE, fields::ALBUM, fields::YEAR, fields::GENRE, fields::COMMENT,
            fields::ALBUM_ARTIST, fields::DISC, fields::COMPOSER, fields::PUBLISHER, fields::FILM,
        ];
        v.extend(order.map(Column::Field));
        v.extend((0..fields::count()).filter(|i| !order.contains(i)).map(Column::Field));
        v.extend(Self::technical());
        v.push(Column::Check);
        v
    }

    fn technical() -> [Column; 10] {
        use Column::*;
        [Pictures, Bitrate, Vbr, Samplerate, Mode, Encoder, Duration, Size, TagSize, Tags]
    }

    /// Ready-made sets: all, rename, edit, tag, online, playlist.
    pub fn preset(n: usize) -> Vec<Column> {
        let all = Self::all();
        let first_fields = |n: usize| all[4..4 + n].to_vec();
        let mut v = vec![Column::Skip, Column::Name, Column::Result];
        match n {
            0 => return all,
            1 => return vec![Column::Skip, Column::Name, Column::NewName, Column::Result],
            2 => {
                v.push(Column::NewName);
                v.extend(first_fields(11));
            }
            3 => v.extend(all[4..4 + fields::count()].iter().cloned()),
            4 => {
                v.push(Column::NewName);
                v.extend(first_fields(7));
                v.extend([Column::Field(fields::PUBLISHER), Column::Pictures, Column::Duration]);
            }
            _ => {
                v.extend(first_fields(4));
                v.extend(Self::technical());
            }
        }
        v
    }

    pub fn preset_names() -> [&'static str; 6] {
        [
            tr("Alle", "All"),
            tr("Umbenennen", "Rename"),
            tr("Bearbeiten", "Edit"),
            tr("Alle Tags", "Tag"),
            "Online",
            tr("Playlist/Umwandeln", "Playlist/encode"),
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TemplateLine {
    pub value: String,
    pub on: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TemplatePreset {
    pub name: String,
    pub lines: Vec<(usize, String)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    #[default]
    Light,
    Dark,
    System,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub english: bool,
    pub look: Look,
    pub folder: PathBuf,
    pub favourites: Vec<PathBuf>,
    /// Position in `tags::TYPES`; 0 stands for all types.
    pub file_type: usize,
    pub mask: String,
    /// Masks the person wants to keep.
    pub masks: Vec<String>,
    pub sub_folders: bool,
    pub auto_scan: bool,
    pub columns: Vec<Column>,
    pub color_by_bitrate: bool,
    pub low_bitrate: u32,
    pub high_bitrate: u32,
    pub filters: Vec<filter::Rule>,
    pub filter_on: bool,
    pub filter_presets: Vec<filter::Preset>,
    pub template: Vec<TemplateLine>,
    pub template_presets: Vec<TemplatePreset>,
    /// An empty template result does not change the field.
    pub keep_if_empty: bool,
    pub rename_on: bool,
    pub rename_format: String,
    pub rename_formats: Vec<String>,
    pub lower_extension: bool,
    pub illegal: IllegalRules,
    pub pad_name: PadRules,
    pub pad_tags: PadRules,
    pub counter_start: u32,
    pub counter_width: u8,
    pub counter_per_folder: bool,
    pub split: SplitRules,
    pub case: CaseRules,
    pub workflow: Vec<Task>,
    pub id3_version: Id3Version,
    /// Removes ID3v1 and APEv2 from MP3 files when saving.
    pub remove_old_tags: bool,
    /// Largest width and height of a front cover.
    pub cover_max: u32,
    /// Also writes `cover.jpg` next to the songs.
    pub cover_file: bool,
    /// Shows all changes before they are saved in several files.
    pub preview: bool,
    pub padding: usize,
    pub keep_date: bool,
    pub playlist_label: String,
    pub playlist_extended: bool,
    pub playlist_relative: bool,
    pub restructure: crate::files::Options,
    pub duplicates: crate::dup::Options,
    pub presets: Vec<convert::Preset>,
    pub source_after: SourceAfter,
    pub clips: crate::clip::Options,
    /// What "Find and check details" looks for.
    pub look_for: crate::check::Parts,
    pub mb_limit: u32,
    pub mb_score: u32,
    pub mb_seconds: u32,
    pub library_follow: bool,
    pub genres: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        let empty = TemplateLine { value: String::new(), on: false };
        Settings {
            english: false,
            look: Look::default(),
            folder: dirs::audio_dir().or_else(dirs::home_dir).unwrap_or_default(),
            favourites: Vec::new(),
            file_type: 0,
            mask: String::new(),
            masks: Vec::new(),
            sub_folders: false,
            auto_scan: true,
            columns: Column::preset(2),
            color_by_bitrate: false,
            low_bitrate: 113,
            high_bitrate: 159,
            filters: vec![filter::Rule::default()],
            filter_on: false,
            filter_presets: filter::presets(),
            template: vec![empty; fields::count()],
            template_presets: vec![
                TemplatePreset { name: "Künstler – Titel aus Dateiname".into(), lines: vec![(fields::ARTIST, "%F1%".into()), (fields::TITLE, "%F2%".into())] },
                TemplatePreset { name: "Künstler und Titel tauschen".into(), lines: vec![(fields::ARTIST, "%T%".into()), (fields::TITLE, "%A%".into())] },
            ],
            keep_if_empty: true,
            rename_on: false,
            rename_format: "%R%.%T%".into(),
            rename_formats: vec!["%A% - %T%".into(), "%R%.%T%".into()],
            lower_extension: true,
            illegal: IllegalRules::default(),
            pad_name: PadRules::default(),
            pad_tags: PadRules { clean: false, ..Default::default() },
            counter_start: 1,
            counter_width: 1,
            counter_per_folder: true,
            split: SplitRules::default(),
            case: CaseRules::default(),
            workflow: vec![
                Task { active: false, step: Step::Matrix { table: "_; \n---;-\n--;-".into() }, fields: Vec::new() },
                Task { active: false, step: Step::Case { case: Case::Proper }, fields: Vec::new() },
                Task { active: false, step: Step::Parenthesis { pair: "()".into() }, fields: Vec::new() },
                Task { active: false, step: Step::Range { from: 1, len: 1 }, fields: Vec::new() },
            ],
            id3_version: Id3Version::default(),
            remove_old_tags: false,
            cover_max: 1000,
            cover_file: false,
            preview: true,
            padding: 256,
            keep_date: false,
            playlist_label: "(%Y%) %A% - %T%".into(),
            playlist_extended: true,
            playlist_relative: true,
            restructure: Default::default(),
            duplicates: Default::default(),
            presets: convert::presets(),
            source_after: SourceAfter::Leave,
            clips: Default::default(),
            look_for: Default::default(),
            mb_limit: 100,
            mb_score: 80,
            mb_seconds: 2,
            library_follow: true,
            genres: Vec::new(),
        }
    }
}

pub fn folder() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("consigliere")
}

/// Settings and library from the time when the program had its first name.
pub fn take_over() {
    let (new, old) = (folder(), folder().with_file_name("tonkartei"));
    if !new.exists() && old.is_dir() {
        // Without them the program starts with its defaults.
        let _ = std::fs::rename(old, new);
    }
}

impl Settings {
    /// Unreadable settings are set aside, not overwritten.
    pub fn load() -> Self {
        let path = folder().join("settings.json");
        let Ok(text) = std::fs::read(&path) else { return Settings::default() };
        match serde_json::from_slice::<Settings>(&text) {
            Ok(mut s) => {
                s.template.resize(fields::count(), TemplateLine { value: String::new(), on: false });
                s.columns.retain(|c| !matches!(c, Column::Field(i) if *i >= fields::count()));
                s.file_type = s.file_type.min(crate::tags::TYPES.len());
                s
            }
            Err(_) => {
                let _ = std::fs::rename(&path, path.with_extension("broken"));
                Settings::default()
            }
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::library::write_safely(&folder().join("settings.json"), &text).map_err(|e| e.to_string())
    }

    pub fn write_settings(&self) -> WriteSettings {
        WriteSettings { version: self.id3_version, remove_old: self.remove_old_tags, padding: self.padding, keep_date: self.keep_date, undo: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_and_accept_missing_entries() {
        let s = Settings::default();
        let text = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.columns, s.columns);
        let old: Settings = serde_json::from_str("{\"english\":true}").unwrap();
        assert!(old.english && old.rename_format == "%R%.%T%");
    }
}
