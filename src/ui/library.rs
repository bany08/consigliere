//! The library page: tree, list and details.

use std::collections::BTreeSet;

use eframe::egui::{self, collapsing_header::CollapsingState, Color32, RichText, Sense, Ui};
use egui_extras::{Column as Width, TableBuilder};

use super::colors;
use super::grid::{fill, header};
use super::left::rules_editor;
use super::{caption, open_external, pick_folder};
use crate::app::{library_cell, App, Confirmed, Dialog};
use crate::fields::FIELDS;
use crate::filter::{Preset, Rule};
use crate::i18n::tr;
use crate::library::{Playlist, View};
use crate::text;

impl App {
    pub(super) fn library_page(&mut self, ui: &mut Ui) {
        self.library_view();
        let ctx = ui.ctx().clone();
        egui::Panel::left("library tree").resizable(true).default_size(240.0).size_range(170.0..=520.0).show(ui, |ui| self.library_tree(ui));
        egui::Panel::top("library tools").show(ui, |ui| self.library_tools(ui, &ctx));
        egui::Panel::bottom("library sums").show(ui, |ui| {
            let l = &self.libs;
            let (mut ms, mut size, mut rate) = (0, 0, 0u64);
            for &i in &l.shown {
                let Some(f) = self.lib.files.get(i) else { continue };
                ms += f.audio.ms;
                size += f.size;
                rate += f.audio.bitrate as u64;
            }
            let mean = rate.checked_div(l.shown.len() as u64).unwrap_or(0);
            ui.label(format!(
                "{} {}   ·   {}: {}   ·   {}: {} MB   ·   {}: {mean}",
                l.shown.len(), tr("Titel", "tracks"),
                tr("Gesamtdauer", "Total duration"), text::duration(ms),
                tr("Größe", "Size"), text::thousands(size / 1_000_000),
                tr("Bitrate im Mittel", "Average bitrate"),
            ));
        });
        egui::Panel::right("library details").resizable(true).default_size(270.0).size_range(200.0..=520.0).show(ui, |ui| self.library_details(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(colors::list())).show(ui, |ui| self.library_list(ui));
    }

    fn library_tools(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if let Some(e) = &self.lib_error {
            let t = tr("Die gespeicherte Bibliothek ist nicht lesbar und bleibt unverändert liegen:", "The stored library cannot be read and is left untouched:");
            ui.label(RichText::new(format!("{t} {e}")).color(colors::bad()));
        }
        ui.add_enabled_ui(!self.busy() && self.lib_error.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button(tr("➕ Ordner aufnehmen …", "➕ Add folder …")).clicked() {
                    let start = if self.libs.import_folder.is_dir() { &self.libs.import_folder } else { &self.s.folder };
                    if let Some(p) = pick_folder(start) {
                        self.library_import(ctx, p);
                    }
                }
                if ui.button(tr("Fehlende entfernen", "Clean missing")).on_hover_text(tr("Einträge entfernen, deren Datei es nicht mehr gibt", "Remove entries whose file is gone")).clicked() {
                    self.library_clean(ctx);
                }
                if ui.button(tr("Playlist speichern …", "Save playlist …")).clicked() {
                    let list = self.library_entries();
                    self.save_playlist(&list);
                }
                ui.checkbox(&mut self.s.library_follow, tr("Änderungen mitführen", "Keep in sync"))
                    .on_hover_text(tr("Umbenennen und neue Tags auch hier eintragen", "Follow renaming and new tags"));
                ui.separator();
                ui.label("🔍");
                ui.add(egui::TextEdit::singleline(&mut self.libs.search).desired_width(180.0).hint_text(tr("Suchen", "Search")));
                if !self.libs.search.is_empty() && ui.small_button("✖").clicked() {
                    self.libs.search.clear();
                }
                ui.toggle_value(&mut self.libs.use_rules, tr("Genauer suchen", "Advanced"));
            });
            if self.libs.use_rules {
                rules_editor(ui, "library", &mut self.libs.rules);
                if ui.small_button(tr("★ Diese Suche merken", "★ Save this search")).clicked() {
                    let r = &self.libs.rules;
                    let name = r.iter().filter(|r| !r.field.is_empty()).map(|r| format!("{} {} {}", r.field, r.op, r.value)).collect::<Vec<_>>().join(", ");
                    if !name.is_empty() {
                        self.lib.searches.push(Preset { name, rules: r.clone() });
                        self.lib.touch();
                    }
                }
            }
        });
    }

    fn library_tree(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        let before = self.libs.view;
        egui::ComboBox::from_id_salt("view").width(ui.available_width()).selected_text(View::ALL[self.libs.view].name()).show_ui(ui, |ui| {
            for (i, v) in View::ALL.iter().enumerate() {
                ui.selectable_value(&mut self.libs.view, i, v.name());
            }
        });
        if before != self.libs.view {
            self.libs.branch.clear();
            self.libs.playlist = None;
        }
        egui::Panel::bottom("library lists").resizable(true).default_size(220.0).show(ui, |ui| self.library_lists(ui));
        egui::Frame::new().fill(colors::list()).inner_margin(4).show(ui, |ui| {
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.spacing_mut().item_spacing.y = 1.0;
                let mut chosen: Option<Vec<String>> = None;
                let l = &self.libs;
                let everything = l.branch.is_empty() && l.playlist.is_none();
                if ui.selectable_label(everything, format!("{} ({})", tr("Alle Titel", "All tracks"), self.lib.files.len())).clicked() {
                    chosen = Some(Vec::new());
                }
                for (name, children) in &l.tree {
                    let on = |b: &[&String]| l.playlist.is_none() && l.branch.iter().eq(b.iter().copied());
                    if children.is_empty() {
                        if ui.selectable_label(on(&[name]), name).clicked() {
                            chosen = Some(vec![name.clone()]);
                        }
                        continue;
                    }
                    CollapsingState::load_with_default_open(ui.ctx(), egui::Id::unique(("lib", l.view, name)), false)
                        .show_header(ui, |ui| {
                            if ui.selectable_label(on(&[name]), name).clicked() {
                                chosen = Some(vec![name.clone()]);
                            }
                        })
                        .body(|ui| {
                            for c in children {
                                if ui.selectable_label(on(&[name, c]), c).clicked() {
                                    chosen = Some(vec![name.clone(), c.clone()]);
                                }
                            }
                        });
                }
                if let Some(c) = chosen {
                    self.libs.branch = c;
                    self.libs.playlist = None;
                }
            });
        });
    }

    fn library_lists(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        caption(ui, "Playlists");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.libs.new_name).desired_width(ui.available_width() - 34.0).hint_text(tr("Neue Playlist", "New playlist")));
            if ui.button("➕").clicked() && !self.libs.new_name.trim().is_empty() {
                self.lib.playlists.push(Playlist { name: self.libs.new_name.trim().to_string(), files: Vec::new() });
                self.libs.new_name.clear();
                self.lib.touch();
            }
        });
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut remove = None;
            for (i, p) in self.lib.playlists.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.selectable_label(self.libs.playlist == Some(i), format!("♫ {} ({})", p.name, p.files.len())).clicked() {
                        self.libs.playlist = Some(i);
                        self.libs.branch.clear();
                        self.libs.sort = (0, true);
                    }
                    if ui.small_button("✖").on_hover_text(tr("Playlist löschen, die Musik bleibt", "Delete playlist, the music stays")).clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                self.lib.playlists.remove(i);
                self.libs.playlist = None;
                self.lib.touch();
            }
            ui.add_space(4.0);
            caption(ui, tr("Gemerkte Suchen", "Saved searches"));
            let mut remove = None;
            for (i, s) in self.lib.searches.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button(&s.name).clicked() {
                        self.libs.rules = if s.rules.is_empty() { vec![Rule::default()] } else { s.rules.clone() };
                        self.libs.use_rules = true;
                    }
                    if ui.small_button("✖").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                self.lib.searches.remove(i);
                self.lib.touch();
            }
        });
    }

    fn library_list(&mut self, ui: &mut Ui) {
        if self.lib.files.is_empty() {
            ui.centered_and_justified(|ui| {
                let t = tr("Die Bibliothek ist noch leer.\n„Ordner aufnehmen“ liest deine Sammlung ein. Die Dateien bleiben, wo sie sind.", "The library is still empty.\n\"Add folder\" reads your collection. The files stay where they are.");
                ui.label(RichText::new(t).color(colors::faint()));
            });
            return;
        }
        enum Do {
            Select(usize),
            Menu(usize),
            Sort(usize),
            Play(usize),
            Folder(usize),
            Edit,
            Add(usize),
            TakeOut,
            Forget,
            Trash,
            Like(usize, usize),
        }
        let mut todo = None;
        let l = &self.libs;
        let names = [
            "#", tr("Künstler", "Artist"), tr("Titel", "Title"), "Album", "Track", "Genre", tr("Jahr", "Year"), tr("Kanäle", "Channels"),
            "Bitrate", tr("Dauer", "Duration"), tr("Dateigröße", "File size"), "Encoder", tr("Datei", "File"),
        ];
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(1.0, 1.0);
            let mut t = TableBuilder::new(ui).id_salt("library").cell_margin(egui::Margin::ZERO).cell_layout(egui::Layout::left_to_right(egui::Align::Center)).sense(Sense::click()).auto_shrink(false).column(Width::exact(44.0));
            for w in [140.0, 180.0, 140.0, 46.0, 90.0, 46.0, 78.0, 50.0, 52.0, 80.0, 90.0, 400.0] {
                t = t.column(Width::initial(w).at_least(30.0).resizable(true).clip(true));
            }
            t.header(21.0, |mut h| {
                for (n, name) in names.iter().enumerate() {
                    let arrow = if l.sort.0 == n && n > 0 { if l.sort.1 { " ⏶" } else { " ⏷" } } else { "" };
                    let (_, r) = h.col(|ui| header(ui, &format!("{name}{arrow}")));
                    if r.clicked() {
                        todo = Some(Do::Sort(n));
                    }
                }
            })
            .body(|body| {
                body.rows(19.0, l.shown.len(), |mut row| {
                    let n = row.index();
                    let Some(f) = self.lib.files.get(l.shown[n]) else { return };
                    let on = l.selected.contains(&n);
                    for col in 0..names.len() {
                        let (_, r) = row.col(|ui| {
                            fill(ui, if on { ui.visuals().selection.bg_fill } else if n % 2 == 0 { colors::list() } else { colors::list_other() });
                            ui.add_space(4.0);
                            let text = if col == 0 { (n + 1).to_string() } else { library_cell(f, col) };
                            let color = if on { Color32::WHITE } else { colors::text() };
                            ui.add(egui::Label::new(RichText::new(text).size(12.5).color(color)).truncate().selectable(false).sense(Sense::hover()));
                        });
                        if r.double_clicked() {
                            todo = Some(Do::Play(n));
                        } else if r.clicked() {
                            todo = Some(Do::Select(n));
                        } else if r.secondary_clicked() {
                            todo = Some(Do::Menu(n));
                        }
                        r.context_menu(|ui| {
                            let mut item = |ui: &mut Ui, t: &str, d: Do| {
                                if ui.button(t).clicked() {
                                    todo = Some(d);
                                    ui.close();
                                }
                            };
                            item(ui, tr("▶ Abspielen", "▶ Play"), Do::Play(n));
                            item(ui, tr("Ordner zeigen", "Open folder"), Do::Folder(n));
                            item(ui, tr("Zum Bearbeiten öffnen", "Send to edit"), Do::Edit);
                            ui.separator();
                            ui.menu_button(tr("Mehr davon", "Find more of this"), |ui| {
                                for c in [1, 3, 5, 6] {
                                    item(ui, names[c], Do::Like(n, c));
                                }
                            });
                            ui.menu_button(tr("In Playlist", "Add to playlist"), |ui| {
                                for (i, p) in self.lib.playlists.iter().enumerate() {
                                    item(ui, &p.name, Do::Add(i));
                                }
                                if self.lib.playlists.is_empty() {
                                    ui.label(tr("Links unten zuerst eine anlegen", "First create one at the lower left"));
                                }
                            });
                            if l.playlist.is_some() {
                                item(ui, tr("Aus der Playlist nehmen", "Remove from playlist"), Do::TakeOut);
                            }
                            ui.separator();
                            item(ui, tr("Aus der Bibliothek nehmen", "Remove from library"), Do::Forget);
                            item(ui, tr("Datei in den Papierkorb …", "Move file to trash …"), Do::Trash);
                        });
                    }
                });
            });
        });
        let ctx = ui.ctx().clone();
        let path = |app: &App, n: usize| app.libs.shown.get(n).and_then(|&i| app.lib.files.get(i)).map(|f| f.path.clone());
        match todo {
            None => {}
            Some(Do::Select(n)) => {
                let m = ctx.input(|i| i.modifiers);
                let l = &mut self.libs;
                if m.shift {
                    l.selected = (n.min(l.anchor)..=n.max(l.anchor)).collect();
                } else {
                    if !m.command {
                        l.selected.clear();
                    }
                    if !l.selected.remove(&n) {
                        l.selected.insert(n);
                    }
                    l.anchor = n;
                }
            }
            Some(Do::Menu(n)) => {
                if !self.libs.selected.contains(&n) {
                    self.libs.selected = BTreeSet::from([n]);
                }
            }
            Some(Do::Sort(n)) => {
                let (c, up) = self.libs.sort;
                self.libs.sort = (n, c != n || !up);
            }
            Some(Do::Play(n)) => {
                if let Some(p) = path(self, n) {
                    open_external(self, &p);
                }
            }
            Some(Do::Folder(n)) => {
                if let Some(p) = path(self, n).and_then(|p| p.parent().map(|p| p.to_path_buf())) {
                    open_external(self, &p);
                }
            }
            Some(Do::Edit) => {
                if self.unsaved() > 0 {
                    self.status = tr("Bitte zuerst die Änderungen speichern oder verwerfen.", "Please save or discard the changes first.").into();
                } else {
                    let list = self.library_chosen();
                    self.scan_list(&ctx, list);
                }
            }
            Some(Do::Add(i)) => {
                for p in self.library_chosen() {
                    if !self.lib.playlists[i].files.contains(&p) {
                        self.lib.playlists[i].files.push(p);
                    }
                }
                self.lib.touch();
            }
            Some(Do::TakeOut) => {
                let gone = self.library_chosen();
                if let Some(p) = self.libs.playlist.and_then(|p| self.lib.playlists.get_mut(p)) {
                    p.files.retain(|f| !gone.contains(f));
                    self.lib.touch();
                }
            }
            Some(Do::Forget) => {
                let gone = self.library_chosen().into_iter().collect();
                self.lib.remove(&gone);
            }
            Some(Do::Trash) => {
                let text = format!("{} {}", self.libs.selected.len(), tr("Dateien in den Papierkorb legen?", "files: move to the trash?"));
                self.dialog = Some(Dialog::Confirm { text, yes: Confirmed::TrashLibrary });
            }
            Some(Do::Like(n, col)) => {
                let code = ["", "%A%", "", "%L%", "", "%G%", "%Y%"][col];
                if let Some(v) = self.libs.shown.get(n).and_then(|&i| self.lib.files.get(i)).map(|f| library_cell(f, col)) {
                    self.libs.rules = vec![Rule { field: code.into(), op: "=".into(), value: v, or: false }];
                    self.libs.use_rules = true;
                    self.libs.branch.clear();
                    self.libs.playlist = None;
                }
            }
        }
    }

    fn library_details(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let one = self.libs.selected.iter().next().and_then(|n| self.libs.shown.get(*n)).copied();
        let Some(f) = one.and_then(|i| self.lib.files.get(i)).cloned() else {
            ui.add_space(8.0);
            ui.label(RichText::new(tr("Ein Titel zeigt hier seine Angaben.", "Select a track to see its details.")).weak());
            return;
        };
        self.load_quick(&f.path);
        let first = self.quick.as_ref().and_then(|(_, p)| p.first().map(|p| p.data.clone()));
        let texture = first.and_then(|d| self.texture(&ctx, "quick", &d));
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if let Some(t) = texture {
                let w = ui.available_width().min(240.0);
                ui.add(egui::Image::new(&t).max_size(egui::vec2(w, w)));
            }
            for (d, v) in FIELDS.iter().zip(&f.values).filter(|(_, v)| !v.is_empty()) {
                caption(ui, d.name());
                ui.add(egui::Label::new(v).wrap().selectable(true));
            }
            caption(ui, tr("Datei", "File"));
            ui.add(egui::Label::new(f.path.to_string_lossy()).wrap().selectable(true));
        });
    }
}
