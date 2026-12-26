//! Right side: template, quick view and online album data.

use eframe::egui::{self, RichText, Ui};

use super::colors;
use super::{caption, variable_menu};
use crate::app::{App, RightTab};
use crate::cover;
use crate::fields::{self, FIELDS};
use crate::i18n::tr;
use crate::settings::{TemplateLine, TemplatePreset};
use crate::tags::{self, Pic};
use crate::text;

/// Asks for a picture file and loads it.
pub fn choose_picture(folder: &std::path::Path, max: u32) -> Option<Result<Pic, String>> {
    let p = rfd::FileDialog::new().set_directory(folder).add_filter(tr("Bilder", "Pictures"), &["jpg", "jpeg", "png", "gif", "bmp", "webp"]).pick_file()?;
    Some(std::fs::read(&p).map_err(|e| e.to_string()).and_then(|d| cover::prepare(d, max)))
}

pub fn clipboard_picture(max: u32) -> Result<Pic, String> {
    let c = arboard::Clipboard::new().and_then(|mut c| c.get_image()).map_err(|e| e.to_string())?;
    let picture = image::RgbaImage::from_raw(c.width as u32, c.height as u32, c.bytes.into_owned()).ok_or("empty picture")?;
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    cover::prepare(out.into_inner(), max)
}

pub fn picture_type(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, kind: &mut u8) -> bool {
    let names = tags::picture_types();
    let before = *kind;
    egui::ComboBox::from_id_salt(egui::Id::unique(&format!("{id:?}"))).width(150.0).selected_text(names[(*kind as usize).min(20)]).show_ui(ui, |ui| {
        for (i, n) in names.iter().enumerate() {
            ui.selectable_value(kind, i as u8, *n);
        }
    });
    *kind != before
}

impl App {
    pub(super) fn right(&mut self, ui: &mut Ui) {
        egui::Panel::bottom("right tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.right, RightTab::Template, tr("🗒 Vorlage", "🗒 Template"));
                ui.selectable_value(&mut self.right, RightTab::Quick, tr("👁 Schnellansicht", "👁 Quick view"));
                ui.selectable_value(&mut self.right, RightTab::Online, "🌐 Online");
            });
        });
        match self.right {
            RightTab::Template => self.template(ui),
            RightTab::Quick => self.quick_view(ui),
            RightTab::Online => self.online_panel(ui),
        }
    }

    fn template(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            self.template_presets(ui);
            if ui.button("✖").on_hover_text(tr("Vorlage leeren", "Clear template")).clicked() {
                self.s.template.iter_mut().for_each(|l| *l = TemplateLine { value: String::new(), on: false });
            }
            ui.checkbox(&mut self.s.keep_if_empty, tr("Leeres übergehen", "Ignore empty"))
                .on_hover_text(tr("Ergibt eine Vorlage nichts, bleibt der alte Wert stehen.", "If a template yields nothing, the old value stays."));
        });
        egui::Panel::bottom("template bottom").show(ui, |ui| self.template_bottom(ui));
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let name_width = 104.0;
            for (f, line) in FIELDS.iter().zip(&mut self.s.template) {
                ui.push_id(f.code, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(name_width, 19.0), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 0.0, colors::label());
                        let inside = egui::UiBuilder::new().max_rect(rect.shrink2(egui::vec2(4.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center));
                        // A child does not move the cursor, so the column keeps its width.
                        let label = egui::Label::new(RichText::new(f.name()).size(12.5)).truncate();
                        ui.new_child(inside).add(label).on_hover_text(format!("%{}%", f.code));
                        let r = ui.add(egui::TextEdit::singleline(&mut line.value).desired_width(ui.available_width() - 52.0));
                        let picked = variable_menu(ui, &mut line.value);
                        if r.changed() || picked {
                            line.on = !line.value.is_empty();
                        }
                        ui.checkbox(&mut line.on, "").on_hover_text(tr("Benutzen", "Use"));
                    });
                });
            }
        });
    }

    fn template_presets(&mut self, ui: &mut Ui) {
        ui.menu_button(tr("★ Vorlagen …", "★ Presets …"), |ui| {
            let mut remove = None;
            for (i, p) in self.s.template_presets.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button(&p.name).clicked() {
                        self.s.template.iter_mut().for_each(|l| l.on = false);
                        for (f, v) in &p.lines {
                            if let Some(l) = self.s.template.get_mut(*f) {
                                *l = TemplateLine { value: v.clone(), on: true };
                            }
                        }
                        ui.close();
                    }
                    if ui.small_button("✖").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                self.s.template_presets.remove(i);
            }
            ui.separator();
            if ui.button(tr("Diese Vorlage merken", "Save this template")).clicked() {
                let lines: Vec<(usize, String)> = self.s.template.iter().enumerate().filter(|(_, l)| l.on).map(|(i, l)| (i, l.value.clone())).collect();
                if !lines.is_empty() {
                    let name = lines.iter().map(|(i, v)| format!("{} = {v}", FIELDS[*i].name())).collect::<Vec<_>>().join(", ");
                    self.s.template_presets.push(TemplatePreset { name, lines });
                }
            }
        });
    }

    fn template_bottom(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.template_pic_on, tr("Bild", "Picture"));
            ui.checkbox(&mut self.template_pic_append, tr("Anhängen", "Append")).on_hover_text(tr(
                "Auch ein vorhandenes Bild derselben Art behalten. Bilder anderer Art bleiben immer.",
                "Also keep an existing picture of the same kind. Pictures of other kinds always stay.",
            ));
        });
        let mut new = None;
        ui.horizontal(|ui| {
            let shown = self.template_pic.clone().and_then(|p| self.texture(&ctx, "template", &p.data));
            let size = egui::vec2(84.0, 84.0);
            match shown {
                Some(t) => {
                    ui.add(egui::Image::new(&t).fit_to_exact_size(size));
                }
                None => {
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    ui.painter().rect_filled(rect, 0.0, colors::label());
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, tr("kein Bild", "no picture"), egui::FontId::proportional(12.0), colors::faint());
                }
            }
            ui.vertical(|ui| {
                if ui.button(tr("Laden …", "Load …")).clicked() {
                    new = choose_picture(&self.s.folder, self.s.cover_max);
                }
                if ui.button(tr("Einfügen", "Paste")).on_hover_text(tr("Bild aus der Zwischenablage", "Picture from the clipboard")).clicked() {
                    new = Some(clipboard_picture(self.s.cover_max));
                }
                if ui.button(tr("Entfernen", "Remove")).clicked() {
                    self.template_pic = None;
                    self.template_pic_on = false;
                }
            });
        });
        match new {
            Some(Ok(p)) => {
                self.template_pic = Some(p);
                self.template_pic_on = true;
                self.textures.remove("template");
            }
            Some(Err(e)) => self.status = format!("{}: {e}", tr("Bild nicht lesbar", "Picture not readable")),
            None => {}
        }
        if let Some(p) = &mut self.template_pic {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut p.description).desired_width(90.0).hint_text(tr("Beschreibung", "Description")));
                picture_type(ui, "template", &mut p.kind);
            });
        }
        ui.separator();
        ui.checkbox(&mut self.s.rename_on, tr("Dateiname", "Filename")).on_hover_text(tr("Beim Aktualisieren auch umbenennen", "Also rename when updating"));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.s.rename_format).desired_width(ui.available_width() - 62.0));
            variable_menu(ui, &mut self.s.rename_format);
            ui.menu_button("★", |ui| {
                for f in self.s.rename_formats.clone() {
                    if ui.button(&f).clicked() {
                        self.s.rename_format = f;
                    }
                }
                ui.separator();
                if ui.button(tr("Dieses Format merken", "Save this format")).clicked() && !self.s.rename_formats.contains(&self.s.rename_format) {
                    self.s.rename_formats.push(self.s.rename_format.clone());
                }
                if ui.button(tr("Dieses Format vergessen", "Remove this format")).clicked() {
                    self.s.rename_formats.retain(|f| *f != self.s.rename_format);
                }
            });
        });
        ui.add_space(4.0);
    }

    fn quick_view(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let Some(path) = self.rows.get(self.cursor.0).map(|r| r.data.path.clone()) else {
            ui.label(tr("Keine Zeile gewählt.", "No row selected."));
            return;
        };
        self.load_quick(&path);
        let first = self.quick.as_ref().and_then(|(_, p)| p.first().map(|p| p.data.clone()));
        let texture = first.and_then(|d| self.texture(&ctx, "quick", &d));
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if let Some(t) = texture {
                let w = ui.available_width().min(260.0);
                ui.add(egui::Image::new(&t).max_size(egui::vec2(w, w)));
            }
            let row = &self.rows[self.cursor.0];
            let list = FIELDS.iter().zip(&row.values).map(|(f, v)| (f.name(), v)).chain(row.user.iter().map(|(k, v)| (k.as_str(), v)));
            for (name, v) in list.filter(|(_, v)| !v.is_empty()) {
                caption(ui, name);
                ui.add(egui::Label::new(v).wrap().selectable(true));
            }
        });
    }

    fn online_panel(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.add_space(4.0);
        let w = (ui.available_width() - 70.0).max(100.0);
        egui::Grid::new("online search").num_columns(2).show(ui, |ui| {
            ui.label(tr("Künstler", "Artist"));
            let a = ui.add(egui::TextEdit::singleline(&mut self.online.artist).desired_width(w));
            ui.end_row();
            ui.label("Album");
            let b = ui.add(egui::TextEdit::singleline(&mut self.online.album).desired_width(w));
            ui.end_row();
            if (a.lost_focus() || b.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.online_search(&ctx);
            }
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(self.net.is_none(), egui::Button::new(tr("🔍 Bei MusicBrainz suchen", "🔍 Search MusicBrainz"))).clicked() {
                self.online_search(&ctx);
            }
            if self.net.is_some() {
                ui.spinner();
            }
        });
        if !self.online.message.is_empty() {
            ui.add(egui::Label::new(RichText::new(&self.online.message).size(12.0)).wrap());
        }
        let mut load = None;
        if !self.online.releases.is_empty() {
            egui::Frame::new().fill(colors::list()).inner_margin(3).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("releases").max_height(170.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (i, r) in self.online.releases.iter().enumerate() {
                        let text = format!("{} – {}\n{} · {} {} · {} {} {}", r.artist, r.title, r.date, r.tracks, tr("Titel", "tracks"), r.media, r.country, r.label);
                        let label = egui::Button::selectable(self.online.chosen == Some(i), RichText::new(text).size(12.0)).wrap();
                        if ui.add(label).clicked() {
                            load = Some(i);
                        }
                    }
                });
            });
        }
        if let Some(i) = load {
            self.online_load(&ctx, i);
        }
        let Some(album) = self.online.loaded.clone() else { return };
        ui.separator();
        let cover = self.online.cover.clone().and_then(|c| self.texture(&ctx, "online", &c));
        let active = self.active();
        ui.horizontal(|ui| {
            if let Some(t) = cover {
                ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(84.0, 84.0)));
            }
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(format!("{} – {}", album.release.artist, album.release.title)).strong()).wrap());
                ui.label(format!("{} {}", album.release.date, album.release.label));
                if active.len() != album.songs.len() {
                    let text = format!("{} {} / {} {}", album.songs.len(), tr("Titel", "tracks"), active.len(), tr("Zeilen in der Liste", "rows in the list"));
                    ui.label(RichText::new(text).color(colors::bad()));
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            let u = &mut self.online.using;
            for (on, name) in [
                (&mut u.artist, tr("Künstler", "Artist")),
                (&mut u.album, "Album"),
                (&mut u.year, tr("Jahr", "Year")),
                (&mut u.track, "Track"),
                (&mut u.title, tr("Titel", "Title")),
                (&mut u.composer, tr("Komponist", "Composer")),
                (&mut u.publisher, tr("Herausgeber", "Publisher")),
                (&mut u.credits, tr("Beteiligte", "Credits")),
                (&mut u.cover, tr("Titelbild", "Cover")),
            ] {
                ui.checkbox(on, name);
            }
        });
        if ui.add_enabled(!self.busy(), egui::Button::new(tr("★ In die Liste übernehmen", "★ Put into the list"))).clicked() {
            self.online_apply();
        }
        caption(ui, tr("Die Titel werden der Reihe nach zugeordnet. F3 und F4 verschieben Zeilen.", "Tracks are matched in order. F3 and F4 move rows."));
        egui::ScrollArea::vertical().id_salt("songs").auto_shrink(false).show(ui, |ui| {
            for (n, song) in album.songs.iter().enumerate() {
                let row = active.get(n).map(|&i| &self.rows[i]);
                let off = row.is_some_and(|r| song.ms > 0 && r.data.audio.ms.abs_diff(song.ms) > self.s.mb_seconds as u64 * 1000);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{:>2}", song.number)).monospace());
                    let time = if song.ms > 0 { text::duration(song.ms) } else { "–".into() };
                    ui.label(if off { RichText::new(format!("⚠ {time}")).color(colors::bad()) } else { RichText::new(time) })
                        .on_hover_text(tr("Dauer laut Datenbank", "Duration in the database"));
                    ui.add(egui::Label::new(&song.title).truncate());
                });
                if let (true, Some(r)) = (off, row) {
                    let title = &r.values[fields::TITLE];
                    ui.label(RichText::new(format!("      {} {}: {title}", tr("Datei", "File"), text::duration(r.data.audio.ms))).size(11.5).color(colors::faint()));
                }
            }
        });
    }
}
