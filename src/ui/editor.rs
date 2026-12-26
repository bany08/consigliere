//! Window with all tags of one file.

use eframe::egui::{self, RichText, Ui};

use super::colors;
use super::right::{choose_picture, clipboard_picture, picture_type};
use crate::app::{App, Pick, TagEditor};
use crate::fields::{self, FIELDS};
use crate::i18n::tr;
use crate::tags::Pic;
use crate::vars;

/// The eleven fields shown first.
const STANDARD: [usize; 11] = [
    fields::TITLE, fields::ARTIST, fields::ALBUM, fields::ALBUM_ARTIST, fields::TRACK, fields::DISC, fields::YEAR, fields::GENRE,
    fields::COMPOSER, fields::PUBLISHER, fields::COMMENT,
];

fn lines(ui: &mut Ui, values: &mut [String], list: impl Iterator<Item = usize>, genres: &[String]) {
    egui::Grid::new("fields").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
        for i in list {
            ui.label(FIELDS[i].name());
            ui.horizontal(|ui| {
                let extra = if i == fields::GENRE || i == fields::RATING { 34.0 } else { 0.0 };
                let w = (ui.available_width() - extra).max(200.0);
                if i == fields::COMMENT {
                    ui.add(egui::TextEdit::multiline(&mut values[i]).desired_rows(3).desired_width(w));
                } else {
                    ui.add(egui::TextEdit::singleline(&mut values[i]).desired_width(w));
                }
                if i == fields::GENRE {
                    ui.menu_button("⏷", |ui| {
                        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                            for g in genres.iter().map(String::as_str).chain(lofty::id3::v1::GENRES.iter().copied()) {
                                if ui.button(g).clicked() {
                                    values[i] = g.to_string();
                                    ui.close();
                                }
                            }
                        });
                    });
                }
                if i == fields::RATING {
                    ui.menu_button("⏷", |ui| {
                        for n in 1..=5 {
                            if ui.button("★".repeat(n)).clicked() {
                                values[i] = n.to_string();
                                ui.close();
                            }
                        }
                    });
                }
            });
            ui.end_row();
        }
    });
}

/// Editable list of pairs, for user fields and people.
fn pairs(ui: &mut Ui, id: &str, list: &mut Vec<(String, String)>, first: &str, second: &str) {
    let mut remove = None;
    for (i, (a, b)) in list.iter_mut().enumerate() {
        ui.push_id((id, i), |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(a).desired_width(180.0).hint_text(first));
                ui.add(egui::TextEdit::singleline(b).desired_width(ui.available_width() - 34.0).hint_text(second));
                if ui.small_button("✖").clicked() {
                    remove = Some(i);
                }
            });
        });
    }
    if let Some(i) = remove {
        list.remove(i);
    }
    if ui.button(tr("➕ Hinzufügen", "➕ Add")).clicked() {
        list.push(Default::default());
    }
}

impl App {
    pub(super) fn editor_window(&mut self, ctx: &egui::Context) {
        let Some(mut e) = self.editor.take() else { return };
        let Some(row) = self.rows.get(e.row) else { return };
        let title = row.data.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut open = true;
        // Some(0) closes; Some(±1) goes to the neighbour. The second value keeps the changes.
        let mut next: Option<(i32, bool)> = None;
        egui::Window::new(format!("{}: {title}", tr("Tags bearbeiten", "Edit tags")))
            .id(egui::Id::unique("tag editor"))
            .open(&mut open)
            .collapsible(false)
            .default_size([660.0, 520.0])
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let tabs = [
                        tr("Standard", "Standard").to_string(),
                        tr("Erweitert", "Extended").to_string(),
                        tr("Eigene & Sortierung", "User & sorting").to_string(),
                        tr("Liedtext", "Lyrics").to_string(),
                        format!("{} ({})", tr("Bilder", "Pictures"), e.pics.len()),
                        tr("Beteiligte & Adressen", "People & URLs").to_string(),
                        match e.compared().iter().filter(|k| e.differs(k)).count() {
                            0 => tr("Vergleich", "Compare").to_string(),
                            n => format!("⚠ {} ({n})", tr("Vergleich", "Compare")),
                        },
                    ];
                    for (i, t) in tabs.into_iter().enumerate() {
                        ui.selectable_value(&mut e.tab, i, t);
                    }
                });
                ui.separator();
                egui::Panel::bottom("editor buttons").show(ui, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let (first, last) = (e.row == 0, e.row + 1 >= self.rows.len());
                        for (text, step, keep, on) in [
                            (tr("◀ Voriges", "◀ Previous"), -1, false, !first),
                            (tr("Nächstes ▶", "Next ▶"), 1, false, !last),
                            (tr("◀ Merken & voriges", "◀ Save & previous"), -1, true, !first),
                            (tr("Merken & nächstes ▶", "Save & next ▶"), 1, true, !last),
                            (tr("Merken & schließen", "Save & close"), 0, true, true),
                            (tr("Abbrechen", "Cancel"), 0, false, true),
                        ] {
                            if ui.add_enabled(on, egui::Button::new(text)).clicked() {
                                next = Some((step, keep));
                            }
                        }
                    });
                    ui.label(RichText::new(tr("In die Datei kommen die Änderungen mit „Aktualisieren“ (F8).", "\"Update\" (F8) writes the changes to the file.")).size(11.5).weak());
                });
                if let Some(err) = &e.error {
                    ui.label(RichText::new(err).color(colors::bad()));
                }
                egui::ScrollArea::vertical().auto_shrink(false).id_salt(("editor", e.tab)).show(ui, |ui| self.editor_tab(ui, &mut e));
            });
        if !open {
            next = Some((0, false));
        }
        let row = e.row;
        let tab = e.tab;
        self.editor = Some(e);
        if let Some((step, keep)) = next {
            if keep {
                self.keep_editor();
            }
            self.editor = None;
            if step != 0 {
                self.open_editor((row as i32 + step).max(0) as usize, tab);
            }
        }
    }

    fn editor_tab(&mut self, ui: &mut Ui, e: &mut TagEditor) {
        match e.tab {
            0 => lines(ui, &mut e.values, STANDARD.into_iter(), &self.s.genres),
            1 => {
                let rest = (0..fields::count())
                    .filter(|i| !STANDARD.contains(i) && *i != fields::LYRICS && !fields::is_sorting(*i) && !fields::is_people_or_url(*i));
                lines(ui, &mut e.values, rest, &[]);
            }
            2 => {
                lines(ui, &mut e.values, (0..fields::count()).filter(|i| fields::is_sorting(*i)), &[]);
                ui.separator();
                ui.label(tr("Eigene Felder", "User fields"));
                pairs(ui, "user", &mut e.user, tr("Name", "Name"), tr("Wert", "Value"));
            }
            3 => {
                ui.add_sized(ui.available_size(), egui::TextEdit::multiline(&mut e.values[fields::LYRICS]));
            }
            4 => self.editor_pictures(ui, e),
            6 => self.editor_compare(ui, e),
            _ => {
                ui.label(tr("Beteiligte", "Involved people"));
                pairs(ui, "people", &mut e.people, tr("Aufgabe", "Role"), tr("Name", "Name"));
                ui.separator();
                lines(ui, &mut e.values, (0..fields::count()).filter(|i| fields::is_people_or_url(*i) && FIELDS[*i].code != "IP"), &[]);
            }
        }
    }

    /// All tags of the file side by side. A click takes a value for all of them.
    fn editor_compare(&mut self, ui: &mut Ui, e: &mut TagEditor) {
        use egui_extras::{Column as Width, TableBuilder};
        let text = match e.sides.len() {
            0 => tr("Diese Datei enthält höchstens eine Art von Tags. Es gibt nichts zu vergleichen.", "This file has at most one kind of tag. There is nothing to compare."),
            1 => tr("Diese Datei enthält nur einen Tag. Es gibt nichts zu vergleichen.", "This file has only one tag. There is nothing to compare."),
            _ => tr(
                "Rot weicht vom geltenden Wert ab. Ein Klick übernimmt einen Wert für alle Tags; „Merken“ und „Aktualisieren“ speichern ihn.",
                "Red differs from the value that counts. A click takes a value for all tags; \"Save\" here and then \"Update\" write it.",
            ),
        };
        ui.add(egui::Label::new(text).wrap());
        if e.sides.is_empty() {
            return;
        }
        if e.sides.len() > 1 {
            ui.checkbox(&mut e.only_different, tr("Nur Unterschiede zeigen", "Show only differences"));
        }
        let mut keys = e.compared();
        if e.only_different {
            keys.retain(|k| e.differs(k) || e.picked.contains(k));
        }
        let mut chosen = None;
        let w = ui.available_width() - 110.0;
        TableBuilder::new(ui)
            .striped(true)
            .vscroll(false)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Width::initial(102.0).clip(true).resizable(true))
            .columns(Width::initial(w / (e.sides.len() + 1) as f32 - 9.0).clip(true).resizable(true), e.sides.len() + 1)
            .header(20.0, |mut h| {
                for t in [tr("Feld", "Field"), tr("Gilt", "Counts")].into_iter().chain(e.sides.iter().map(|s| s.name.as_str())) {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(22.0, keys.len(), |mut row| {
                    let key = &keys[row.index()];
                    let name = match key {
                        Pick::Field(i) => FIELDS[*i].name(),
                        Pick::User(k) => k,
                    };
                    let line = |v: &str| v.replace(['\r', '\n'], " ");
                    for t in [RichText::new(name), RichText::new(line(e.current(key))).strong()] {
                        row.col(|ui| {
                            ui.add(egui::Label::new(t).truncate());
                        });
                    }
                    for (n, s) in e.sides.iter().enumerate() {
                        let v = match key {
                            Pick::Field(i) => &s.values[*i],
                            Pick::User(k) => s.user_value(k),
                        };
                        row.col(|ui| {
                            if v.is_empty() {
                                ui.weak("–");
                                return;
                            }
                            let good = e.agrees(s, key);
                            let t = if good { RichText::new(line(v)) } else { RichText::new(line(v)).color(colors::bad()) };
                            let r = ui.add(egui::Button::selectable(good && e.picked.contains(key), t).truncate());
                            if r.on_hover_text(v).clicked() {
                                chosen = Some((n, key.clone()));
                            }
                        });
                    }
                });
            });
        if e.sides.len() > 1 && keys.is_empty() {
            ui.label(RichText::new(tr("Alle Tags stimmen überein.", "All tags agree.")).color(colors::good()));
        }
        if let Some((n, key)) = chosen {
            e.pick(n, key);
        }
    }

    fn editor_pictures(&mut self, ui: &mut Ui, e: &mut TagEditor) {
        let ctx = ui.ctx().clone();
        let folder = self.rows[e.row].data.path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut new: Option<Result<Pic, String>> = None;
        ui.horizontal(|ui| {
            if ui.button(tr("Aus Datei …", "From file …")).clicked() {
                new = choose_picture(&folder, self.s.cover_max);
            }
            if ui.button(tr("Aus Zwischenablage", "From clipboard")).clicked() {
                new = Some(clipboard_picture(self.s.cover_max));
            }
        });
        let mut remove = None;
        let mut save = None;
        for (i, p) in e.pics.iter_mut().enumerate() {
            ui.separator();
            ui.horizontal(|ui| {
                // The key follows the content, so pictures keep their image after one is removed.
                let key = format!("editor {} {} {:?}", e.row, p.data.len(), p.data.get(p.data.len() / 2..p.data.len() / 2 + 8));
                match self.texture(&ctx, &key, &p.data) {
                    Some(t) => {
                        ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(130.0, 130.0)));
                    }
                    None => {
                        ui.label(tr("Bild nicht lesbar", "Picture not readable"));
                    }
                }
                ui.vertical(|ui| {
                    if picture_type(ui, ("editor", i), &mut p.kind) {
                        e.pics_changed = true;
                    }
                    let r = ui.add(egui::TextEdit::singleline(&mut p.description).hint_text(tr("Beschreibung", "Description")));
                    e.pics_changed |= r.changed();
                    ui.label(format!("{} · {} KB", p.mime, p.data.len().div_ceil(1024)));
                    ui.horizontal(|ui| {
                        if ui.button(tr("Speichern als …", "Save as …")).clicked() {
                            save = Some(i);
                        }
                        if ui.button(tr("Entfernen", "Remove")).clicked() {
                            remove = Some(i);
                        }
                    });
                });
            });
        }
        if let Some(i) = remove {
            e.pics.remove(i);
            e.pics_changed = true;
        }
        if let Some(i) = save {
            let ext = if e.pics[i].mime == "image/png" { "png" } else { "jpg" };
            let name = format!("{}.{ext}", vars::stem(&self.rows[e.row].data.path));
            if let Some(p) = rfd::FileDialog::new().set_directory(&folder).set_file_name(name).save_file() {
                e.error = std::fs::write(&p, &e.pics[i].data).err().map(|x| x.to_string());
            }
        }
        match new {
            Some(Ok(p)) => {
                e.pics.push(p);
                e.pics_changed = true;
                e.error = None;
            }
            Some(Err(x)) => e.error = Some(format!("{}: {x}", tr("Bild nicht lesbar", "Picture not readable"))),
            None => {}
        }
    }
}
