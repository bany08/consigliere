//! Page for excerpts: choose songs, find the right place, check the details, export.

use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, Sense, Ui};
use egui_extras::{Column as Width, TableBuilder};

use super::colors;
use super::grid::{check_mark, fill, header};
use super::{caption, open_external, pick_folder};
use crate::app::{App, ClipColumn, Dialog};
use crate::i18n::tr;
use crate::text::Case;
use crate::{clip, convert, fields, quiz, text};

/// Entry for seconds, shown as minutes and seconds. Both "75" and "1:15" can be typed.
fn time(ui: &mut Ui, seconds: &mut u32, max: u32) -> egui::Response {
    ui.add(
        egui::DragValue::new(seconds)
            .range(0..=max)
            .speed(0.5)
            .custom_formatter(|n, _| format!("{}:{:02}", n as u32 / 60, n as u32 % 60))
            .custom_parser(|s| match s.split_once(':') {
                Some((m, s)) => Some(m.trim().parse::<f64>().ok()? * 60.0 + s.trim().parse::<f64>().ok()?),
                None => s.trim().parse().ok(),
            }),
    )
}

/// General values are pale, those of the song itself are not.
fn own_color(ui: &mut Ui, own: bool) {
    ui.visuals_mut().override_text_color = Some(if own { colors::text() } else { colors::faint() });
}

/// What the menu of a song can do.
enum Act {
    Open { folder: bool },
    Tags,
    LookUp,
    /// The value goes to all checked songs, or only where it is missing.
    Fill { column: ClipColumn, only_empty: bool },
    Case(usize, Case),
    Revert,
    Remove,
}

/// The song a menu belongs to.
#[derive(Clone, Copy)]
struct Song {
    row: usize,
    on: bool,
    changed: bool,
    /// How many songs are checked.
    checked: usize,
}

/// Menu for a right click. `value` is the column, its field and its text.
fn menu(r: &egui::Response, song: Song, value: Option<(ClipColumn, usize, &str)>, act: &mut Option<(usize, Act)>) {
    r.context_menu(|ui| {
        let mut item = |ui: &mut Ui, on: bool, text: &str, hint: &str, a: Act| {
            let r = ui.add_enabled(on, egui::Button::new(text));
            if (if hint.is_empty() { r } else { r.on_hover_text(hint) }).clicked() {
                *act = Some((song.row, a));
                ui.close();
            }
        };
        if let Some((column, field, text)) = value {
            let all = song.checked;
            // One title for many songs makes no sense.
            if field != fields::TITLE {
                let short: String = text.chars().take(30).collect();
                let short = if short.len() < text.len() { format!("{short}…") } else { short };
                let hint = tr("Vorhandene Werte werden ersetzt. In die Dateien kommt es erst mit „Aktualisieren“.", "Replaces present values. Only \"Update\" writes to the files.");
                if text.trim().is_empty() {
                    let t = format!("{} ({all})", tr("Dieses Feld bei allen angekreuzten leeren", "Empty this field in all checked songs"));
                    item(ui, all > 0, &t, hint, Act::Fill { column, only_empty: false });
                } else {
                    let t = format!("„{short}“ {} ({all})", tr("bei allen angekreuzten eintragen", "for all checked songs"));
                    item(ui, all > 0, &t, hint, Act::Fill { column, only_empty: false });
                    let t = format!("„{short}“ {}", tr("nur eintragen, wo es fehlt", "only where it is missing"));
                    item(ui, all > 0, &t, tr("Bei den angekreuzten Liedern", "For the checked songs"), Act::Fill { column, only_empty: true });
                }
            }
            if column != ClipColumn::Year {
                let t = if song.on { format!("{} ({all})", tr("Schreibweise, alle angekreuzten", "Case, all checked")) } else { tr("Schreibweise, dieses Lied", "Case, this song").into() };
                ui.menu_button(t, |ui| {
                    for c in Case::ALL {
                        item(ui, true, c.name(), "", Act::Case(field, c));
                    }
                });
            }
            ui.separator();
        }
        item(ui, true, tr("▶ Ganzes Lied abspielen", "▶ Play the whole song"), "", Act::Open { folder: false });
        item(ui, true, tr("Ordner zeigen", "Open folder"), "", Act::Open { folder: true });
        ui.separator();
        item(ui, true, tr("Alle Tags bearbeiten …", "Full tag edit …"), "", Act::Tags);
        item(ui, true, tr("Zum Lied nachschlagen …", "Look up the song …"), "", Act::LookUp);
        item(ui, song.changed, tr("Änderungen an diesem Lied verwerfen", "Discard changes to this song"), "", Act::Revert);
        item(ui, true, tr("Aus der Liste nehmen", "Remove from list"), tr("Die Datei bleibt, „Einlesen“ zeigt sie wieder.", "The file stays, \"Scan\" shows it again."), Act::Remove);
    });
}

/// Text box that fills its cell.
fn input(ui: &mut Ui, value: &mut String, missing: bool, changed: bool) -> egui::Response {
    let color = if changed { colors::changed() } else { colors::text() };
    let hint = if missing { tr("fehlt", "missing") } else { "" };
    let edit = egui::TextEdit::singleline(value)
        .margin(egui::Margin::symmetric(4, 1))
        .align(egui::Align2::LEFT_CENTER)
        .text_color(color)
        .hint_text(hint)
        .background_color(Color32::TRANSPARENT);
    ui.add_sized(ui.available_size(), edit)
}

fn open_folder(ui: &mut Ui, o: &clip::Options, open: &mut bool) {
    *open |= ui.add_enabled(o.folder.is_dir(), egui::Button::new(tr("Zielordner öffnen", "Open target folder"))).clicked();
}

impl App {
    pub(super) fn clips_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("clip tools").show(ui, |ui| {
            ui.add_enabled_ui(!self.busy(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    let chosen = self.checked();
                    let there = self.s.clips.folder.is_dir();
                    let ready = !chosen.is_empty() && there && self.clip_missing().is_empty();
                    let hint = if chosen.is_empty() {
                        tr("Erst Lieder ankreuzen", "First check some songs")
                    } else if !there {
                        tr("Rechts fehlt noch der Zielordner", "Choose a target folder on the right")
                    } else {
                        tr("Ein Hilfsprogramm fehlt, siehe rechts", "A helper program is missing, see the right side")
                    };
                    let button = egui::Button::new(format!("✂ {} ({})", tr("Ausschnitte erstellen", "Make excerpts"), chosen.len()));
                    if ui.add_enabled(ready, button).on_disabled_hover_text(hint).clicked() {
                        self.make_clips(&ctx);
                    }
                    self.update_button(ui);
                    self.undo_button(ui);
                    self.scan_button(ui);
                    ui.separator();
                    if ui.button(tr("Alle ankreuzen", "Check all")).clicked() {
                        self.mark_clips(true);
                    }
                    if ui.button(tr("Keine", "None")).clicked() {
                        self.mark_clips(false);
                    }
                    ui.separator();
                    let hint = tr(
                        "Sucht Jahr, Genre und Film/Serie der angekreuzten Lieder und prüft Künstler und Titel. Was gesucht wird, stellst du im nächsten Fenster ein.\nEs wird nichts überschrieben: Alles Gefundene ist erst ein Vorschlag.",
                        "Finds year, genre and film/series of the checked songs and checks artist and title. The next window lets you choose what to look for.\nNothing is overwritten: everything found is a proposal first.",
                    );
                    let button = egui::Button::new(tr("🌐 Angaben suchen und prüfen …", "🌐 Find and check details …"));
                    if ui.add_enabled(!chosen.is_empty(), button).on_hover_text(hint).on_disabled_hover_text(tr("Erst Lieder ankreuzen", "First check some songs")).clicked() {
                        self.open_check(&chosen);
                    }
                    ui.menu_button(tr("🔧 Werkzeuge", "🔧 Tools"), |ui| {
                        if ui.button(tr("Texte aufräumen …", "Workflow …")).on_hover_text(tr("Ersetzen, Schreibweise, Klammern entfernen, bei allen angekreuzten Liedern", "Replace, case, remove parenthesis, for all checked songs")).clicked() {
                            self.dialog = Some(Dialog::Workflow);
                        }
                        ui.menu_button(format!("{} ({})", tr("Schreibweise der angekreuzten", "Case of the checked songs"), chosen.len()), |ui| {
                            for f in [fields::TITLE, fields::ARTIST, fields::FILM, fields::GENRE] {
                                ui.menu_button(fields::FIELDS[f].name(), |ui| {
                                    for c in Case::ALL {
                                        if ui.add_enabled(!chosen.is_empty(), egui::Button::new(c.name())).clicked() {
                                            self.case_rows(&chosen, f, c);
                                        }
                                    }
                                });
                            }
                        });
                        let hint = tr("Füllt leere Film-Felder aus Alben wie „Name (Original Soundtrack)“", "Fills empty film fields from albums such as \"Name (Original Soundtrack)\"");
                        if ui.button(tr("Filme am Album erkennen", "Recognise films by album")).on_hover_text(hint).clicked() {
                            self.films_from_albums();
                        }
                    });
                    let gaps = |f: &dyn Fn(&crate::app::Row) -> bool| chosen.iter().filter(|&&i| f(&self.rows[i])).count();
                    for (n, name) in [
                        (gaps(&|r| r.values[fields::TITLE].trim().is_empty()), tr("ohne Titel", "without title")),
                        (gaps(&|r| r.values[fields::ARTIST].trim().is_empty()), tr("ohne Künstler", "without artist")),
                        (gaps(&|r| r.year().is_empty()), tr("ohne Jahr", "without year")),
                    ] {
                        if n > 0 {
                            ui.label(RichText::new(format!("{n} {name}")).color(colors::bad()));
                        }
                    }
                });
            });
        });
        egui::Panel::right("clip options").resizable(true).default_size(270.0).size_range(230.0..=460.0).show(ui, |ui| {
            ui.add_enabled_ui(!self.busy(), |ui| self.clip_options(ui));
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(colors::list())).show(ui, |ui| self.clip_list(ui));
        if self.player.is_some() {
            // Notices the end of the sound.
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    /// Programs that are needed for the chosen format but not installed.
    fn clip_missing(&self) -> Vec<&'static str> {
        clip::chosen(&self.s.presets, &self.s.clips).map_or(vec![tr("ein Format", "a format")], |p| convert::missing(p.tool))
    }

    fn clip_options(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let missing = self.clip_missing();
        let mut open = false;
        let own = self.own_times();
        let mut forget = false;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let o = &mut self.s.clips;
            caption(ui, tr("Wofür", "Purpose"));
            let mut other = ui.radio_value(&mut o.online, false, tr("Zum Anhören, mit Kartenliste", "For listening, with a card list")).changed();
            other |= ui.radio_value(&mut o.online, true, tr("Für das Online-Quiz", "For the online quiz")).changed();
            if other {
                // The results belong to the other kind of excerpts.
                self.clips.values_mut().for_each(|m| m.result = None);
            }
            ui.add_space(6.0);
            egui::Grid::new("clip times").num_columns(2).show(ui, |ui| {
                ui.label(tr("Länge", "Length"));
                ui.add(egui::DragValue::new(&mut o.seconds).range(5..=600).suffix(" s"));
                ui.end_row();
                ui.label(tr("Beginnt sonst bei", "Starts at, if not set"));
                time(ui, &mut o.start, 3600);
                ui.end_row();
            });
            let hint = tr(
                "Links lassen sich Beginn und Länge für jedes Lied einstellen: Zahl ziehen oder anklicken und eintippen. Consigliere merkt sich beides, auch für den nächsten Export.",
                "Start and length can be set for every song in the list: drag the number, or click and type. Consigliere remembers both, also for the next export.",
            );
            ui.add(egui::Label::new(RichText::new(hint).weak()).wrap());
            if own > 0 {
                let hint = tr("Vergisst Beginn und Länge der angekreuzten Lieder. Dann gelten wieder die beiden Werte oben.", "Forgets start and length of the checked songs. Then the two values above count again.");
                let t = format!("{} ({own})", tr("Eigene Zeiten zurücksetzen", "Reset own times"));
                forget = ui.button(t).on_hover_text(hint).clicked();
            }
            ui.checkbox(&mut o.fade, tr("Sanft ein- und ausblenden", "Fade in and out"));
            ui.add_space(6.0);

            caption(ui, tr("Zielordner", "Target folder"));
            ui.horizontal(|ui| {
                let mut path = o.folder.to_string_lossy().into_owned();
                if ui.add(egui::TextEdit::singleline(&mut path).desired_width(ui.available_width() - 34.0)).changed() {
                    o.folder = PathBuf::from(path);
                }
                if ui.button("🗁").on_hover_text(tr("Ordner auswählen", "Choose folder")).clicked() {
                    if let Some(p) = pick_folder(if o.folder.is_dir() { &o.folder } else { &self.s.folder }) {
                        o.folder = p;
                    }
                }
            });
            if !o.folder.is_dir() {
                ui.label(RichText::new(tr("Bitte einen Ordner wählen.", "Please choose a folder.")).color(colors::bad()));
            }
            ui.add_space(6.0);

            caption(ui, "Format");
            let current = clip::chosen(&self.s.presets, o).map_or("", |p| p.name.as_str());
            let mut chosen = None;
            egui::ComboBox::from_id_salt("clip preset").width(ui.available_width()).selected_text(current).show_ui(ui, |ui| {
                for p in clip::usable(&self.s.presets, o.online) {
                    if ui.selectable_label(p.name == current, &p.name).clicked() {
                        chosen = Some(p.name.clone());
                    }
                }
            });
            if let Some(p) = chosen {
                o.preset = p;
            }
            if !missing.is_empty() {
                let t = tr("Dafür fehlt auf diesem Rechner:", "Missing on this computer:");
                ui.label(RichText::new(format!("{t} {}", missing.join(", "))).color(colors::bad()));
            }
            ui.add_space(6.0);

            if o.online {
                caption(ui, tr("Das entsteht im Zielordner", "What the target folder gets"));
                for t in [
                    tr("• Je Lied eine MP3 ohne Tags. Ihr Name ist eine Kennung, die nichts verrät.", "• An MP3 without tags for every song. Its name is a mark that gives nothing away."),
                    tr("• Das Titelbild unter demselben Namen als JPG, höchstens 600 Punkte groß, falls die Datei eines hat.", "• The cover under the same name as JPG, up to 600 pixels, if the file has one."),
                    tr("• „songs.csv“ mit Kennung, Interpret, Titel, Jahr, Kategorien (aus dem Genre), Name der Musikdatei und Film/Serie, „infos.csv“ mit den eigenen Infos (🔎).", "• \"songs.csv\" with mark, artist, title, year, categories (from the genre), name of the music file and film/series, \"infos.csv\" with your own facts (🔎)."),
                    tr("Beim ersten Mal wird die Kennung in der Musikdatei gespeichert und bleibt dann. Noch einmal erstellt, ersetzt ein Lied seinen alten Ausschnitt und seine Zeilen.", "The first time, the mark is saved in the music file and stays. Made again, a song replaces its old excerpt and its lines."),
                ] {
                    ui.add(egui::Label::new(RichText::new(t).weak()).wrap());
                }
                ui.add_space(8.0);
                open_folder(ui, o, &mut open);
                return;
            }
            caption(ui, tr("Dateinamen", "Filenames"));
            ui.radio_value(&mut o.hidden_names, false, tr("001 - Künstler - Titel", "001 - Artist - Title"));
            ui.radio_value(&mut o.hidden_names, true, tr("001 (verrät nichts)", "001 (gives nothing away)"));
            ui.add_space(6.0);

            caption(ui, tr("Angaben zum Lied", "Details of the song"));
            ui.checkbox(&mut o.tags, tr("in die Ausschnitte schreiben", "write into the excerpts"))
                .on_hover_text(tr("Titel, Künstler, Jahr, Film und Bild. Ein Abspielgerät kann sie anzeigen.", "Title, artist, year, film and picture. A player may show them."));
            ui.checkbox(&mut o.list, tr("Kartenliste dazulegen", "Add a card list")).on_hover_text(tr(
                "Tabelle „Kartenliste.csv“ mit Nummer, Datei, Titel, Künstler, Jahr, Film und Genre. Weitere Ausschnitte werden angehängt.",
                "Table \"Kartenliste.csv\" with number, file, title, artist, year, film and genre. Further excerpts are added to it.",
            ));
            ui.add_space(8.0);
            open_folder(ui, o, &mut open);
        });
        if forget {
            self.forget_times();
        }
        if open {
            let p = self.s.clips.folder.clone();
            open_external(self, &p);
        }
    }

    fn clip_list(&mut self, ui: &mut Ui) {
        if self.rows.is_empty() {
            let nothing = self.nothing_fits();
            ui.centered_and_justified(|ui| {
                let t = if self.busy() {
                    tr("Dateien werden gelesen …", "Reading files …")
                } else if let Some(why) = &nothing {
                    why
                } else {
                    tr(
                        "Links einen Ordner mit Musik anklicken.\nLinks unten schließt „Unterordner“ auch die Ordner darunter ein.",
                        "Click a folder with music on the left.\n\"Sub folders\" at the lower left includes the folders below.",
                    )
                };
                ui.label(RichText::new(t).color(colors::faint()));
            });
            return;
        }
        let can_play = convert::installed("ffplay");
        let mut play = None;
        let mut look = None;
        let mut marked = None;
        let mut act = None;
        let checked = self.checked().len();
        // The song whose cover is wanted, and the one whose pictures are to be edited.
        let (mut hovered, mut pictures) = (None, None);
        let (cover, editing) = (self.clip_cover.clone(), self.editor.is_some());
        let (sorted, mut sort) = (self.clip_sort, None);
        let busy = self.busy();
        let (default, seconds, online) = (self.s.clips.start, self.s.clips.seconds, self.s.clips.online);
        let playing = self.player.as_ref().map(|p| p.path.clone());
        let (rows, clips, clips_changed) = (&mut self.rows, &mut self.clips, &mut self.clips_changed);
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(1.0, 1.0);
            if busy {
                ui.disable();
            }
            let mut t = TableBuilder::new(ui)
                .id_salt("clips")
                .cell_margin(egui::Margin::ZERO)
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .auto_shrink(false)
                .sense(Sense::click())
                .column(Width::exact(28.0))
                .column(Width::exact(30.0))
                .column(Width::exact(32.0));
            for w in [48.0, 44.0, 46.0, 106.0, 84.0, 40.0, 62.0, 50.0, 38.0, 40.0, 62.0, 116.0] {
                t = t.column(Width::initial(w).at_least(34.0).resizable(true).clip(true));
            }
            t.header(21.0, |mut h| {
                use ClipColumn::*;
                for (name, column) in [
                    ("", Some(On)),
                    ("", None),
                    ("", None),
                    (tr("Beginn", "Start"), Some(Start)),
                    (tr("Länge", "Length"), Some(Length)),
                    (tr("Gesamt", "Total"), Some(Total)),
                    (tr("Titel", "Title"), Some(Field(fields::TITLE))),
                    (tr("Künstler", "Artist"), Some(Field(fields::ARTIST))),
                    (tr("Jahr", "Year"), Some(Year)),
                    (tr("Film/Serie", "Film/series"), Some(Field(fields::FILM))),
                    ("Genre", Some(Field(fields::GENRE))),
                    (tr("Bild", "Cover"), Some(Picture)),
                    ("Infos", Some(Facts)),
                    (tr("Quelle", "Source"), Some(Source)),
                    (tr("Ziel", "Target"), Some(Target)),
                ] {
                    let arrow = match sorted {
                        Some((c, up)) if column == Some(c) => if up { "⏶" } else { "⏷" },
                        _ => "",
                    };
                    let (_, r) = h.col(|ui| header(ui, format!("{name} {arrow}").trim()));
                    let hint = if column == Some(On) { tr("Klick: angekreuzte Lieder nach oben", "Click: checked songs to the top") } else { tr("Klick: sortieren, noch einmal: umgekehrt", "Click: sort, once more: the other way round") };
                    if let (Some(c), true) = (column, column.is_some() && r.on_hover_text(hint).clicked()) {
                        sort = Some(c);
                    }
                }
            })
            .body(|body| {
                body.rows(23.0, rows.len(), |mut line| {
                    let i = line.index();
                    let row = &mut rows[i];
                    let mark = clips.get(&row.data.path).cloned().unwrap_or_default();
                    let mut new = mark.clone();
                    let song = Song { row: i, on: mark.on, changed: row.tags_changed(), checked };
                    let back = if mark.on { colors::tint(0x93b9ce) } else { colors::list() };
                    line.col(|ui| {
                        fill(ui, colors::margin());
                        let hint = tr("Mit gedrückter Umschalttaste: alle Lieder vom zuletzt angeklickten Häkchen bis hierher", "With Shift: all songs from the box clicked last up to here");
                        ui.interact(ui.max_rect(), egui::Id::unique(("clip mark", i)), Sense::hover()).on_hover_text(hint);
                        if check_mark(ui, mark.on) {
                            marked = Some((i, ui.input(|i| i.modifiers.shift)));
                        }
                    });
                    line.col(|ui| {
                        fill(ui, back);
                        let here = playing.as_ref() == Some(&row.data.path);
                        let button = egui::Button::new(if here { "⏹" } else { "▶" }).small();
                        let hint = if can_play { tr("Ausschnitt anhören", "Listen to the excerpt") } else { tr("Zum Anhören fehlt auf diesem Rechner: ffplay", "Missing on this computer for listening: ffplay") };
                        ui.add_space(3.0);
                        if ui.add_enabled(can_play, button).on_hover_text(hint).on_disabled_hover_text(hint).clicked() {
                            play = Some(i);
                        }
                    });
                    line.col(|ui| {
                        fill(ui, back);
                        ui.add_space(3.0);
                        let hint = tr("Zum Lied nachschlagen: Originalversion, Jahr, Wissenswertes", "Look up the song: original version, year, background");
                        if ui.add(egui::Button::new("🔎").small()).on_hover_text(hint).clicked() {
                            look = Some(i);
                        }
                    });
                    line.col(|ui| {
                        fill(ui, back);
                        // The latest start that still leaves room for the whole length.
                        let last = clip::window(row.data.audio.ms, u32::MAX, mark.seconds.unwrap_or(seconds)).0 as u32;
                        let mut start = mark.start.unwrap_or(default).min(last);
                        own_color(ui, mark.start.is_some());
                        let r = time(ui, &mut start, last);
                        menu(&r, song, None, &mut act);
                        if r.changed() {
                            new.start = Some(start);
                        }
                    });
                    line.col(|ui| {
                        fill(ui, back);
                        let mut len = mark.seconds.unwrap_or(seconds);
                        own_color(ui, mark.seconds.is_some());
                        let r = ui.add(egui::DragValue::new(&mut len).range(5..=600).suffix(" s"));
                        menu(&r, song, None, &mut act);
                        if r.changed() {
                            new.seconds = Some(len);
                        }
                    });
                    let (_, cell) = line.col(|ui| {
                        fill(ui, back);
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(text::duration(row.data.audio.ms)).size(12.5).color(colors::text())).selectable(false));
                    });
                    menu(&cell, song, None, &mut act);
                    let year = row.year_field();
                    let no_year = row.year().is_empty();
                    for f in [fields::TITLE, fields::ARTIST, year, fields::FILM, fields::GENRE] {
                        line.col(|ui| {
                            let changed = row.values[f] != row.data.values[f];
                            let missing = mark.on && f != fields::FILM && f != fields::GENRE && (row.values[f].trim().is_empty() || f == year && no_year);
                            fill(ui, if missing { colors::tint(0xe0453a) } else { back });
                            let r = input(ui, &mut row.values[f], missing, changed);
                            let column = if f == year { ClipColumn::Year } else { ClipColumn::Field(f) };
                            menu(&r, song, Some((column, f, &row.values[f])), &mut act);
                            if r.changed() {
                                row.result = None;
                            }
                        });
                    }
                    let count = |ui: &mut Ui, text: String, there: bool, changed: bool| {
                        fill(ui, back);
                        ui.add_space(8.0);
                        let color = if changed { colors::changed() } else if there { colors::text() } else { colors::faint() };
                        ui.add(egui::Label::new(RichText::new(text).size(12.5).color(color)).selectable(false).sense(Sense::hover()));
                    };
                    let n = row.picture_count();
                    let text = match n {
                        0 => "–".to_string(),
                        1 => "✔".into(),
                        n => format!("✔ {n}"),
                    };
                    let (_, cell) = line.col(|ui| count(ui, text, n > 0, row.pics.is_some()));
                    let cell = cell.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_ui(|ui| {
                        if n > 0 {
                            hovered = Some(i);
                            match cover.as_ref().filter(|c| c.0 == row.data.path) {
                                Some((_, Some(t))) => {
                                    ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(220.0, 220.0)));
                                }
                                Some((_, None)) => {
                                    ui.label(tr("Bild nicht lesbar", "Picture not readable"));
                                }
                                None => ui.ctx().request_repaint(),
                            }
                        } else {
                            ui.label(tr("Kein Titelbild", "No cover"));
                        }
                        ui.label(tr("Klick: Bilder ansehen, einfügen oder ändern", "Click: see, add or change pictures"));
                    });
                    menu(&cell, song, None, &mut act);
                    if cell.clicked() && !editing {
                        pictures = Some(i);
                    }
                    let facts = quiz::facts(&row.user);
                    let text = if facts.is_empty() { "–".to_string() } else { facts.len().to_string() };
                    let (_, cell) = line.col(|ui| count(ui, text, !facts.is_empty(), facts != quiz::facts(&row.data.user)));
                    let cell = cell.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_ui(|ui| {
                        ui.set_max_width(360.0);
                        if facts.is_empty() {
                            ui.label(tr("Noch keine Info", "No facts yet"));
                        }
                        for f in &facts {
                            ui.add(egui::Label::new(format!("• {}", f.text)).wrap());
                        }
                        ui.label(tr("Klick: Infos ansehen, ergänzen oder ändern", "Click: see, add or change facts"));
                    });
                    menu(&cell, song, None, &mut act);
                    if cell.clicked() {
                        look = Some(i);
                    }
                    let file = |p: &std::path::Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let result = match &mark.result {
                        Some(Ok(p)) => (format!("✔ {}", file(p)), colors::good()),
                        Some(Err(e)) => (format!("✖ {e}"), colors::bad()),
                        None if online => match quiz::id_of(&row.data.user) {
                            Ok(Some(id)) => (id, colors::text()),
                            Ok(None) => (tr("neu, Kennung folgt", "new, mark follows").into(), colors::faint()),
                            Err(e) => (format!("✖ {e}"), colors::bad()),
                        },
                        None => (String::new(), colors::text()),
                    };
                    for (t, color) in [(file(&row.data.path), colors::text()), result] {
                        let (_, cell) = line.col(|ui| {
                            fill(ui, back);
                            ui.add_space(4.0);
                            let label = ui.add(egui::Label::new(RichText::new(&t).size(12.5).color(color)).truncate().selectable(false).sense(Sense::hover()));
                            if !t.is_empty() {
                                label.on_hover_text(&t);
                            }
                        });
                        menu(&cell, song, None, &mut act);
                    }
                    let timed = new.start != mark.start || new.seconds != mark.seconds;
                    *clips_changed |= timed;
                    if timed {
                        clips.insert(row.data.path.clone(), new);
                    }
                });
            });
        });
        match hovered {
            None => self.clip_cover = None,
            Some(i) if self.clip_cover.as_ref().is_none_or(|c| c.0 != self.rows[i].data.path) => self.load_clip_cover(&ui.ctx().clone(), i),
            Some(_) => {}
        }
        if let Some((i, act)) = act {
            self.clip_act(&ui.ctx().clone(), i, act);
            return;
        }
        if let Some((i, range)) = marked {
            self.mark_clip(i, range);
        }
        if let Some(c) = sort {
            self.sort_clips_by(c);
            return;
        }
        if let Some(i) = play {
            self.play_clip(i);
        }
        if let Some(i) = pictures {
            self.open_editor(i, 4);
        }
        if let Some(i) = look {
            self.look_up(&ui.ctx().clone(), i);
        }
    }

    fn clip_act(&mut self, ctx: &egui::Context, i: usize, act: Act) {
        match act {
            Act::Open { folder } => {
                let p = self.rows[i].data.path.clone();
                let p = if folder { p.parent().map(|p| p.to_path_buf()).unwrap_or(p) } else { p };
                open_external(self, &p);
            }
            Act::Tags => self.open_editor(i, 0),
            Act::LookUp => self.look_up(ctx, i),
            Act::Fill { column, only_empty } => self.fill_clips(i, column, only_empty),
            Act::Case(field, case) => {
                let rows = if self.clip_on(&self.rows[i]) { self.checked() } else { vec![i] };
                self.case_rows(&rows, field, case);
            }
            Act::Revert => self.revert_rows(&[i]),
            Act::Remove => {
                self.selected = [i].into();
                self.remove_rows();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Page, PicChange};
    use crate::ui::check::tests::frame;
    use egui::{Event, PointerButton};

    #[test]
    fn a_click_on_a_heading_sorts_the_excerpts() {
        let (dir, _) = crate::tags::tests::samples("sorted");
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        a.page = Page::Clips;
        let n = a.rows.len();
        for (i, r) in a.rows.iter_mut().enumerate() {
            r.values[fields::TITLE] = format!("Lied {}", (i * 7) % n + 5);
            r.values[fields::YEAR] = (1990 + i).to_string();
            r.values[fields::ORIGINAL_YEAR].clear();
        }
        let titles = |a: &App| a.rows.iter().map(|r| r.values[fields::TITLE].clone()).collect::<Vec<_>>();
        let mut time = 1.0;
        let mut click = |a: &mut App, head: &str| {
            let pos = (0..4).filter_map(|_| frame(&ctx, a, &mut time, Vec::new(), head)).last().expect("the heading is shown");
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
                frame(&ctx, a, &mut time, events, "");
            }
        };
        click(&mut a, "Titel");
        let up = titles(&a);
        // Numbers count as numbers: 5, 6, … 9, 10.
        assert_eq!((up[0].as_str(), up[5].as_str(), a.clip_sort), ("Lied 5", "Lied 10", Some((ClipColumn::Field(fields::TITLE), true))));
        click(&mut a, "Titel ⏶");
        assert_eq!(titles(&a), up.into_iter().rev().collect::<Vec<_>>());
        click(&mut a, "Jahr");
        assert_eq!((a.rows[0].year(), a.rows[n - 1].year()), ("1990", (1989 + n).to_string().as_str()));
        // Checked songs come first, and each keeps its own mark.
        let last = a.rows[n - 1].data.path.clone();
        a.clips.entry(last.clone()).or_default().on = true;
        a.sort_clips_by(ClipColumn::On);
        assert_eq!((&a.rows[0].data.path, a.clip_on(&a.rows[0]), a.clip_on(&a.rows[1])), (&last, true, false));
        for c in [ClipColumn::Start, ClipColumn::Length, ClipColumn::Total, ClipColumn::Picture, ClipColumn::Facts, ClipColumn::Source, ClipColumn::Target] {
            a.sort_clips_by(c);
            assert_eq!((a.rows.len(), a.sort), (n, None));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_menu_works_on_checked_songs() {
        let (dir, _) = crate::tags::tests::samples("menu");
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        a.page = Page::Clips;
        let n = a.rows.len();
        for (i, r) in a.rows.iter_mut().enumerate() {
            for (f, v) in [(fields::TITLE, format!("lied {i}")), (fields::ARTIST, "band".into()), (fields::GENRE, if i == 1 { "Pop" } else { "" }.into()), (fields::FILM, String::new())] {
                r.values[f] = v;
            }
        }
        a.rows[0].values[fields::GENRE] = "Schlager".into();
        for i in 0..4 {
            a.mark_clip(i, false);
        }
        let mut time = 1.0;
        let mut click = |a: &mut App, text: &str, button: PointerButton| {
            let pos = (0..4).filter_map(|_| frame(&ctx, a, &mut time, Vec::new(), text)).last().unwrap_or_else(|| panic!("{text} is not shown"));
            let press = |pressed| Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(pos)], vec![press(true)], vec![press(false)], vec![], vec![]] {
                frame(&ctx, a, &mut time, events, "");
            }
        };
        let genres = |a: &App| a.rows.iter().take(5).map(|r| r.values[fields::GENRE].clone()).collect::<Vec<_>>();
        // What is there already stays, and unchecked songs too.
        click(&mut a, "Schlager", PointerButton::Secondary);
        click(&mut a, "„Schlager“ nur eintragen, wo es fehlt", PointerButton::Primary);
        assert_eq!(genres(&a), ["Schlager", "Pop", "Schlager", "Schlager", ""]);
        click(&mut a, "Pop", PointerButton::Secondary);
        click(&mut a, "„Pop“ bei allen angekreuzten eintragen (4)", PointerButton::Primary);
        assert_eq!(genres(&a), ["Pop", "Pop", "Pop", "Pop", ""]);
        assert!(a.status.starts_with("3 "), "{}", a.status);
        // A checked song stands for all of them, another one for itself.
        let titles = |a: &App| a.rows.iter().take(6).map(|r| r.values[fields::TITLE].clone()).collect::<Vec<_>>();
        a.clip_act(&ctx, 1, Act::Case(fields::TITLE, Case::Proper));
        a.clip_act(&ctx, 5, Act::Case(fields::TITLE, Case::Upper));
        assert_eq!(titles(&a), ["Lied 0", "Lied 1", "Lied 2", "Lied 3", "lied 4", "LIED 5"]);
        // The steps for tidying run on the checked ones only.
        a.s.workflow = vec![text::Task { active: true, step: text::Step::Matrix { table: "ied;IED".into() }, fields: vec![fields::TITLE] }];
        click(&mut a, "🔧 Werkzeuge", PointerButton::Primary);
        click(&mut a, "Texte aufräumen …", PointerButton::Primary);
        assert!(matches!(a.dialog, Some(Dialog::Workflow)));
        click(&mut a, "▶ Auf angekreuzte Lieder anwenden (4)", PointerButton::Primary);
        assert_eq!(titles(&a), ["LIED 0", "LIED 1", "LIED 2", "LIED 3", "lied 4", "LIED 5"]);
        a.dialog = None;
        // The same from the toolbar, one menu inside the other.
        let artists = |a: &App| a.rows.iter().take(5).map(|r| r.values[fields::ARTIST].clone()).collect::<Vec<_>>();
        click(&mut a, "🔧 Werkzeuge", PointerButton::Primary);
        click(&mut a, "Schreibweise der angekreuzten (4)", PointerButton::Primary);
        click(&mut a, fields::FIELDS[fields::ARTIST].name(), PointerButton::Primary);
        click(&mut a, Case::Upper.name(), PointerButton::Primary);
        assert_eq!(artists(&a), ["BAND", "BAND", "BAND", "BAND", "band"]);
        click(&mut a, "LIED 2", PointerButton::Secondary);
        click(&mut a, "Änderungen an diesem Lied verwerfen", PointerButton::Primary);
        assert!(!a.rows[2].tags_changed() && a.rows[1].tags_changed());
        click(&mut a, "LIED 1", PointerButton::Secondary);
        click(&mut a, "Aus der Liste nehmen", PointerButton::Primary);
        assert_eq!((a.rows.len(), a.rows[1].tags_changed(), a.checked().len()), (n - 1, false, 3));
        // The year goes where the list shows it.
        for (year, first) in [("2004", "1982"), ("1999", "")] {
            let r = if first.is_empty() { 3 } else { 0 };
            (a.rows[r].values[fields::YEAR], a.rows[r].values[fields::ORIGINAL_YEAR]) = (year.into(), first.into());
        }
        a.mark_clips(true);
        a.fill_clips(3, ClipColumn::Year, false);
        assert_eq!((a.rows[0].year(), a.rows[0].values[fields::YEAR].as_str()), ("1999", "2004"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shift_checks_a_range() {
        let (dir, _) = crate::tags::tests::samples("ranged");
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        a.page = Page::Clips;
        let n = a.rows.len();
        assert!(n >= 7);
        for (i, r) in a.rows.iter_mut().enumerate() {
            r.values[fields::TITLE] = format!("Lied {i}");
        }
        let mut time = 1.0;
        let mut click = |a: &mut App, row: usize, shift: bool| {
            // The boxes are in the first column, three columns before the start.
            // The list moves down when the tools above it need a second line.
            let mut at = |text: &str| (0..4).filter_map(|_| frame(&ctx, a, &mut time, Vec::new(), text)).last().expect("it is shown");
            let pos = egui::pos2(at("Beginn").x - 105.0, at(&format!("Lied {row}")).y);
            let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
            for events in [vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![Event::ModifiersChanged(Default::default())]] {
                frame(&ctx, a, &mut time, events, "");
            }
        };
        let on = |a: &App| (0..n).filter(|&i| a.clip_on(&a.rows[i])).collect::<Vec<_>>();
        click(&mut a, 4, false);
        assert_eq!(on(&a), [4]);
        // Upwards and downwards, always on from the last one.
        click(&mut a, 2, true);
        assert_eq!(on(&a), [2, 3, 4]);
        click(&mut a, 6, true);
        assert_eq!(on(&a), [2, 3, 4, 5, 6]);
        // The same way they are unchecked.
        click(&mut a, 3, false);
        click(&mut a, 5, true);
        assert_eq!(on(&a), [2, 6]);
        // Without a beginning only the one that was clicked changes.
        a.mark_clips(false);
        click(&mut a, 4, true);
        assert_eq!(on(&a), [4]);
        // The range follows the order on the screen.
        let last = a.rows[4].data.path.clone();
        a.sort_clips_by(ClipColumn::Field(fields::TITLE));
        a.sort_clips_by(ClipColumn::Field(fields::TITLE));
        assert_eq!(a.rows[n - 5].data.path, last);
        a.mark_clip(n - 1, true);
        assert_eq!(on(&a), (n - 5..n).collect::<Vec<_>>());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn covers_and_facts_are_shown_and_opened() {
        let (dir, _) = crate::tags::tests::samples("pictured");
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        (a.page, a.s.sub_folders) = (Page::Clips, true);
        a.rows.truncate(2);
        for r in &mut a.rows {
            r.pics = Some(PicChange::Replace(Vec::new()));
            quiz::set_facts(&mut r.user, &[]);
        }
        let green = crate::cover::prepare(crate::cover::tests::png(40, 40), 100).unwrap();
        a.rows[0].pics = Some(PicChange::Replace(vec![green.clone(), green]));
        let fact = |t: &str| quiz::Fact { text: t.into(), source: String::new() };
        quiz::set_facts(&mut a.rows[0].user, &[fact("Erste"), fact("Zweite"), fact("Dritte")]);
        let first = a.rows[0].data.path.clone();
        let mut time = 1.0;
        let mut at = |a: &mut App, text: &str| (0..4).filter_map(|_| frame(&ctx, a, &mut time, Vec::new(), text)).last().unwrap_or_else(|| panic!("{text} is not shown"));
        let (picture, facts) = (at(&mut a, "✔ 2"), at(&mut a, "3"));
        let mut time = 10.0;
        // The cover and the facts appear when the pointer rests on them.
        frame(&ctx, &mut a, &mut time, vec![Event::PointerMoved(picture)], "");
        assert!((0..40).any(|_| frame(&ctx, &mut a, &mut time, Vec::new(), "Klick: Bilder ansehen, einfügen oder ändern").is_some()));
        frame(&ctx, &mut a, &mut time, Vec::new(), "");
        assert!(matches!(&a.clip_cover, Some((p, Some(_))) if *p == first));
        frame(&ctx, &mut a, &mut time, vec![Event::PointerMoved(facts)], "");
        assert!((0..40).any(|_| frame(&ctx, &mut a, &mut time, Vec::new(), "• Zweite").is_some()));
        assert!(a.clip_cover.is_none());
        // A click opens what belongs to it.
        let mut click = |a: &mut App, pos| {
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(pos)], vec![button(true)], vec![button(false)]] {
                frame(&ctx, a, &mut time, events, "");
            }
        };
        click(&mut a, picture);
        assert!(a.editor.take().is_some_and(|e| (e.row, e.tab, e.pics.len()) == (0, 4, 2)));
        // Those without come first, then the other way round.
        a.sort_clips_by(ClipColumn::Picture);
        assert_eq!((a.rows[0].picture_count(), a.rows[1].picture_count()), (0, 2));
        a.sort_clips_by(ClipColumn::Facts);
        a.sort_clips_by(ClipColumn::Facts);
        assert_eq!(quiz::facts(&a.rows[0].user).len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
