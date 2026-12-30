//! Drawing the window. Each file here covers one area of it.

mod check;
mod clips;
pub mod colors;
mod dialogs;
mod editor;
mod grid;
mod left;
mod library;
mod lookup;
mod organize;
mod right;

use std::path::PathBuf;

use eframe::egui::{self, Key, Modifiers, RichText, Ui};

use crate::app::{App, Confirmed, ConvertState, Dialog, Page, RightTab, What};
use crate::i18n::tr;
use crate::settings::{Column, Look};
use crate::tags::Sync;
use crate::text::Case;
use crate::vars;

/// Small caption above an input, as used throughout the side panels.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(colors::link()).size(12.0));
}

/// Button that opens the list of placeholders and appends the chosen one.
pub fn variable_menu(ui: &mut Ui, target: &mut String) -> bool {
    let mut changed = false;
    ui.menu_button("%", |ui| {
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            ui.set_min_width(300.0);
            for (code, meaning) in vars::list() {
                if ui.button(format!("{code}   {meaning}")).clicked() {
                    target.push_str(&code);
                    changed = true;
                    ui.close();
                }
            }
        });
    })
    .response
    .on_hover_text(tr("Platzhalter einfügen", "Insert placeholder"));
    changed
}

pub fn pick_folder(start: &std::path::Path) -> Option<PathBuf> {
    rfd::FileDialog::new().set_directory(start).pick_folder()
}

pub fn open_external(app: &mut App, path: &std::path::Path) {
    if let Err(e) = open::that_detached(path) {
        app.status = format!("{}: {e}", tr("Lässt sich nicht öffnen", "Cannot be opened"));
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        colors::apply(ctx, self.s.look);
        self.receive();
        self.listen(ctx);
        if self.page != Page::Clips || self.player.as_mut().is_some_and(|p| p.finished()) {
            self.player = None;
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.unsaved() > 0 || self.busy() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                let text = if self.busy() {
                    tr("Es wird gerade gearbeitet. Trotzdem beenden?", "Work is in progress. Quit anyway?").to_string()
                } else {
                    format!("{} {}", self.unsaved(), tr("Zeilen sind noch nicht gespeichert. Trotzdem beenden?", "rows are not saved yet. Quit anyway?"))
                };
                self.dialog = Some(Dialog::Confirm { text, yes: Confirmed::Quit });
            } else {
                self.quitting = true;
            }
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if let Some(first) = dropped.first() {
            if first.is_dir() {
                self.guarded(ctx, Confirmed::OpenFolder(first.clone()));
            } else if self.unsaved() == 0 {
                self.scan_list(ctx, dropped.into_iter().filter(|p| crate::tags::is_audio(p)).collect());
            }
        }
        self.shortcuts(ctx);
        if self.clips_changed && !ctx.input(|i| i.pointer.any_down()) {
            self.save_times();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        egui::Panel::top("menu").show(ui, |ui| self.menu(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        egui::Panel::top("pages").show(ui, |ui| self.pages(ui));
        if self.page == Page::Library {
            self.library_page(ui);
        } else {
            if self.show_tree {
                egui::Panel::left("tree").resizable(true).default_size(264.0).size_range(200.0..=520.0).show(ui, |ui| self.left(ui));
            }
            match self.page {
                Page::Edit => {
                    egui::Panel::top("tools").show(ui, |ui| self.edit_tools(ui));
                    if self.show_right {
                        egui::Panel::right("right").resizable(true).default_size(286.0).size_range(230.0..=620.0).show(ui, |ui| self.right(ui));
                    }
                    egui::CentralPanel::default().frame(egui::Frame::new().fill(colors::list())).show(ui, |ui| self.grid(ui));
                }
                Page::Clips => self.clips_page(ui),
                Page::Restructure => self.restructure_page(ui),
                _ => self.duplicates_page(ui),
            }
        }
        let ctx = ui.ctx().clone();
        self.editor_window(&ctx);
        self.dialogs(&ctx);
    }

    fn on_exit(&mut self) {
        self.player = None;
        self.save_all();
    }
}

impl App {
    fn menu(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let free = !self.busy();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr("Datei", "File"), |ui| {
                ui.add_enabled_ui(free, |ui| {
                    if ui.button(tr("Ordner öffnen …", "Open folder …")).clicked() {
                        if let Some(p) = pick_folder(&self.s.folder) {
                            self.guarded(&ctx, Confirmed::OpenFolder(p));
                        }
                    }
                    if ui.button(tr("Playlist öffnen …", "Open playlist …")).clicked() {
                        self.choose_playlist(&ctx);
                    }
                    ui.separator();
                    self.export_menu(ui);
                    if ui.button(tr("Tabelle einlesen (CSV) …", "Import table (CSV) …")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_directory(&self.s.folder).add_filter("CSV", &["csv", "txt"]).pick_file() {
                            self.load_csv(&p);
                        }
                    }
                    ui.separator();
                    let name = tr("Rückgängig", "Undo");
                    let name = self.undo.last().map_or(name.to_string(), |s| format!("{name}: {}", s.title));
                    let button = egui::Button::new(name).shortcut_text(tr("Strg+Z", "Ctrl+Z"));
                    if ui.add_enabled(!self.undo.is_empty(), button).clicked() {
                        self.undo_last(&ctx);
                    }
                });
                if ui.button(tr("Einstellungen …", "Options …")).clicked() {
                    self.dialog = Some(Dialog::Options(0));
                }
                ui.separator();
                if ui.button(tr("Beenden", "Exit")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button(tr("Ansicht", "View"), |ui| {
                ui.checkbox(&mut self.show_tree, tr("Ordner  (Strg+Q)", "Folders  (Ctrl+Q)"));
                ui.checkbox(&mut self.show_right, tr("Vorlage  (Strg+W)", "Template  (Ctrl+W)"));
                ui.checkbox(&mut self.show_filter, tr("Filter  (Strg+E)", "Filter  (Ctrl+E)"));
                ui.checkbox(&mut self.row_mode, tr("Ganze Zeile markieren  (F6)", "Row mode  (F6)"));
                ui.separator();
                ui.radio_value(&mut self.s.color_by_bitrate, false, tr("Farben nach Tags", "Colours by tags"));
                ui.radio_value(&mut self.s.color_by_bitrate, true, tr("Farben nach Bitrate", "Colours by bitrate"));
                ui.separator();
                if ui.button(tr("Spalten …", "Columns …")).clicked() {
                    self.dialog = Some(Dialog::Columns);
                }
                if ui.button(tr("Protokoll  (F12)", "Log  (F12)")).clicked() {
                    self.dialog = Some(Dialog::Log);
                }
                ui.separator();
                for (look, name) in [
                    (Look::Light, tr("Hell", "Light")),
                    (Look::Dark, tr("Dunkel", "Dark")),
                    (Look::System, tr("Wie das System", "Like the system")),
                ] {
                    ui.radio_value(&mut self.s.look, look, name);
                }
                ui.separator();
                for (english, name) in [(false, "Deutsch"), (true, "English")] {
                    if ui.radio(self.s.english == english, name).clicked() {
                        self.s.english = english;
                        crate::i18n::set_english(english);
                    }
                }
            });
            ui.menu_button(tr("Hilfe", "Help"), |ui| {
                if ui.button(tr("Platzhalter", "Placeholders")).clicked() {
                    self.dialog = Some(Dialog::Variables);
                }
                if ui.button(tr("Mit Claude verbinden …", "Connect Claude …")).clicked() {
                    self.dialog = Some(Dialog::Claude(None));
                }
                if ui.button(tr("Über Consigliere", "About Consigliere")).clicked() {
                    self.dialog = Some(Dialog::About);
                }
            });
        });
    }

    fn choose_playlist(&mut self, ctx: &egui::Context) {
        if self.unsaved() > 0 {
            self.status = tr("Bitte zuerst die Änderungen speichern oder verwerfen.", "Please save or discard the changes first.").into();
        } else if let Some(p) = rfd::FileDialog::new().set_directory(&self.s.folder).add_filter("Playlist", &["m3u", "m3u8", "pls"]).pick_file() {
            self.open_playlist(ctx, &p);
        }
    }

    fn export_menu(&mut self, ui: &mut Ui) {
        let save = |s: &Self, name: &str, ext: &str| rfd::FileDialog::new().set_directory(&s.s.folder).set_file_name(name).add_filter(ext, &[ext]).save_file();
        if ui.button(tr("Playlist speichern …", "Save playlist …")).clicked() {
            let list = self.entries(&self.active());
            self.save_playlist(&list);
        }
        if ui.button(tr("Liste als HTML …", "List as HTML …")).clicked() {
            if let Some(p) = save(self, "Liste.html", "html") {
                let (head, rows) = self.table();
                self.save_text(&p, &crate::lists::html(tr("Musikliste", "Music list"), &head, &rows));
            }
        }
        if ui.button(tr("Liste als CSV …", "List as CSV …")).clicked() {
            if let Some(p) = save(self, "Liste.csv", "csv") {
                let (head, rows) = self.table();
                self.save_text(&p, &format!("\u{feff}{}", crate::lists::csv(&head, &rows, ';', '"')));
            }
        }
    }

    fn pages(&mut self, ui: &mut Ui) {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            for (page, name) in [
                (Page::Edit, tr("✏ Bearbeiten", "✏ Edit")),
                (Page::Restructure, tr("🗁 Ordner umbauen", "🗁 Restructure")),
                (Page::Duplicates, tr("🗐 Doppelte finden", "🗐 Find duplicates")),
                (Page::Library, tr("📚 Bibliothek", "📚 Library")),
                (Page::Clips, tr("✂ Ausschnitte", "✂ Excerpts")),
            ] {
                if ui.selectable_label(self.page == page, name).clicked() {
                    self.finish_edit();
                    self.page = page;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let dark = colors::is_dark();
                let (name, next) = if dark { (tr("Hell", "Light"), Look::Light) } else { (tr("Dunkel", "Dark"), Look::Dark) };
                if ui.button(name).on_hover_text(tr("Zwischen hellem und dunklem Fenster wechseln", "Switch between light and dark window")).clicked() {
                    self.s.look = next;
                }
            });
        });
        ui.add_space(1.0);
    }

    fn edit_tools(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.add_enabled_ui(!self.busy(), |ui| {
            ui.horizontal_wrapped(|ui| {
                self.scan_button(ui);
                ui.menu_button("♫ Playlists", |ui| {
                    if ui.button(tr("Öffnen …", "Open …")).clicked() {
                        self.choose_playlist(&ctx);
                    }
                    self.export_menu(ui);
                });
                let hint = tr("Dateien übergehen, deren Name schon stimmt", "Skip files whose name is already correct");
                if ui.button(tr("Richtige übergehen", "Ignore correct")).on_hover_text(hint).clicked() {
                    self.ignore_correct();
                }
                ui.separator();
                ui.menu_button(tr("▦ Spalten", "▦ Columns"), |ui| {
                    for (n, name) in Column::preset_names().iter().enumerate() {
                        if ui.button(*name).clicked() {
                            self.finish_edit();
                            self.s.columns = Column::preset(n);
                            self.s.color_by_bitrate = n == 5;
                            self.sort = None;
                            self.cursor.1 = 1;
                            if n == 4 {
                                self.open_online();
                            }
                        }
                    }
                    ui.separator();
                    if ui.button(tr("Selbst wählen …", "Choose …")).clicked() {
                        self.dialog = Some(Dialog::Columns);
                    }
                });
                ui.separator();
                if ui.button(tr("★ Übernehmen", "★ Apply")).on_hover_text(tr("Vorlage auf die Liste anwenden (F5)", "Apply template to the list (F5)")).clicked() {
                    self.apply_template();
                }
                self.update_button(ui);
                self.undo_button(ui);
                ui.separator();
                self.tools_menu(ui, &ctx);
                if ui.button("🌐 Online").on_hover_text(tr("Albumdaten bei MusicBrainz suchen", "Search album data at MusicBrainz")).clicked() {
                    self.open_online();
                }
            });
        });
    }

    fn scan_button(&mut self, ui: &mut Ui) {
        if ui.button(tr("🔍 Einlesen", "🔍 Scan")).on_hover_text(tr("Den Ordner neu einlesen (F7)", "Read the folder again (F7)")).clicked() {
            self.guarded(&ui.ctx().clone(), Confirmed::Scan);
        }
    }

    fn undo_button(&mut self, ui: &mut Ui) {
        let hint = tr("Die letzte Änderung an den Dateien zurücknehmen (Strg+Z)", "Take back the latest change to the files (Ctrl+Z)");
        if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(tr("⟲ Rückgängig", "⟲ Undo"))).on_hover_text(hint).clicked() {
            self.undo_last(&ui.ctx().clone());
        }
    }

    fn update_button(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let n = self.unsaved();
        let label = if n > 0 { format!("💾 {} ({n})", tr("Aktualisieren", "Update")) } else { format!("💾 {}", tr("Aktualisieren", "Update")) };
        if ui.button(label).on_hover_text(tr("Änderungen in die Dateien schreiben (F8)", "Write changes to the files (F8)")).clicked() {
            self.update(&ctx, What::Both);
        }
        ui.menu_button("⏷", |ui| {
            if ui.button(tr("Nur Tags schreiben", "Tags only")).clicked() {
                self.update(&ctx, What::Tags);
            }
            if ui.button(tr("Nur umbenennen", "Rename only")).clicked() {
                self.update(&ctx, What::Names);
            }
        });
    }

    fn open_online(&mut self) {
        self.show_right = true;
        self.right = RightTab::Online;
        if self.online.artist.is_empty() && self.online.album.is_empty() {
            if let Some(r) = self.rows.get(self.cursor.0) {
                self.online.artist = r.values[crate::fields::ARTIST].clone();
                self.online.album = r.values[crate::fields::ALBUM].clone();
            }
        }
    }

    fn tools_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        ui.menu_button(tr("🔧 Werkzeuge", "🔧 Tools"), |ui| {
            if ui.button(tr("Texte aufräumen …", "Workflow …")).clicked() {
                self.dialog = Some(Dialog::Workflow);
            }
            ui.menu_button(tr("Schreibweise der Spalte", "Case of the column"), |ui| {
                for c in Case::ALL {
                    if ui.button(c.name()).clicked() {
                        self.change_case(c);
                    }
                }
            });
            if ui.button(tr("Angaben suchen und prüfen …", "Find and check details …")).on_hover_text(tr("Prüft Künstler, Titel und Jahr und sucht fehlende Genres und Filme. Überschrieben wird nichts.", "Checks artist, title and year and finds missing genres and films. Nothing is overwritten.")).clicked() {
                let rows = if self.selected.len() > 1 { self.chosen() } else { self.active() };
                self.open_check(&rows);
            }
            ui.separator();
            ui.menu_button(tr("ID3 abgleichen", "Synchronise ID3"), |ui| {
                for (name, direction, only_empty, remove) in [
                    (tr("ID3v1 → ID3v2 kopieren", "Copy ID3v1 → ID3v2"), Sync::OldToNew, false, false),
                    (tr("ID3v2 → ID3v1 kopieren", "Copy ID3v2 → ID3v1"), Sync::NewToOld, false, false),
                    (tr("ID3v1 → ID3v2, nur Lücken füllen", "ID3v1 → ID3v2, only fill gaps"), Sync::OldToNew, true, false),
                    (tr("ID3v2 → ID3v1, nur Lücken füllen", "ID3v2 → ID3v1, only fill gaps"), Sync::NewToOld, true, false),
                    (tr("ID3v1 nach ID3v2 verschieben", "Move ID3v1 to ID3v2"), Sync::OldToNew, true, true),
                ] {
                    if ui.button(name).clicked() {
                        self.sync(ctx, direction, only_empty, remove);
                    }
                }
            });
            if ui.button(tr("Tags entfernen …", "Remove tags …")).clicked() {
                self.dialog = Some(Dialog::RemoveTags([false; 6]));
            }
            if ui.button(tr("Luft hinter ID3v2 neu setzen", "Reset ID3v2 padding")).clicked() {
                self.each_file(ctx, tr("Dateien aktualisieren", "Updating files"), crate::tags::reset_padding);
            }
            ui.separator();
            if ui.button(tr("Bilder neben die Musik speichern", "Export pictures")).clicked() {
                self.export_pictures();
            }
            if ui.button(tr("Liedtexte neben die Musik speichern", "Export lyrics")).clicked() {
                self.export_lyrics();
            }
            if ui.button(tr("Alle Bilder entfernen", "Remove all pictures")).clicked() {
                self.clear_everywhere(true);
            }
            if ui.button(tr("Alle Liedtexte entfernen", "Remove all lyrics")).clicked() {
                self.clear_everywhere(false);
            }
            ui.separator();
            if ui.button(tr("Ausschnitte …", "Excerpts …")).clicked() {
                self.finish_edit();
                self.page = Page::Clips;
            }
            if ui.button(tr("Umwandeln …", "Convert …")).clicked() {
                let queue = if self.selected.len() > 1 { self.chosen() } else { self.active() };
                let queue = queue.into_iter().map(|i| self.rows[i].data.path.clone()).collect();
                self.dialog = Some(Dialog::Convert(ConvertState { preset: 0, folder: None, queue, log: Vec::new(), edit: false }));
            }
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if let Some(j) = &self.job {
                ui.label(j.title);
                let part = if j.total > 0 { j.done as f32 / j.total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(part).desired_width(180.0).text(format!("{} / {}", j.done, j.total)));
                if ui.small_button(tr("Abbrechen", "Cancel")).clicked() {
                    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some((doing, _)) = &j.doing {
                    ui.add(egui::Label::new(RichText::new(doing).weak()).truncate());
                }
            } else {
                ui.label(&self.status);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.log_unread && ui.small_button(RichText::new(tr("⚠ Meldungen", "⚠ Messages")).color(colors::bad())).clicked() {
                    self.dialog = Some(Dialog::Log);
                }
                if self.page == Page::Edit && !self.rows.is_empty() {
                    let ms: u64 = self.rows.iter().map(|r| r.data.audio.ms).sum();
                    ui.label(format!("{} {}  ·  {}", self.rows.len(), tr("Dateien", "files"), crate::text::duration(ms)));
                }
            });
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() || self.editor.is_some() {
            return;
        }
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if hit(Modifiers::NONE, Key::F12) {
            self.dialog = Some(Dialog::Log);
        }
        if hit(Modifiers::COMMAND, Key::Q) {
            self.show_tree = !self.show_tree;
        }
        if hit(Modifiers::COMMAND, Key::W) {
            self.show_right = !self.show_right;
        }
        if hit(Modifiers::COMMAND, Key::E) {
            self.show_filter = !self.show_filter;
        }
        // In a text field these keys take back typing.
        if !ctx.egui_wants_keyboard_input() && hit(Modifiers::COMMAND, Key::Z) {
            self.undo_last(ctx);
        }
        if self.busy() {
            return;
        }
        if matches!(self.page, Page::Edit | Page::Clips) && hit(Modifiers::NONE, Key::F8) {
            self.update(ctx, What::Both);
        }
        if self.page == Page::Clips && hit(Modifiers::NONE, Key::F7) {
            self.guarded(ctx, Confirmed::Scan);
        }
        if self.page != Page::Edit {
            return;
        }
        if hit(Modifiers::NONE, Key::F5) {
            self.apply_template();
        }
        if hit(Modifiers::NONE, Key::F6) {
            self.row_mode = !self.row_mode;
        }
        if hit(Modifiers::NONE, Key::F7) {
            self.guarded(ctx, Confirmed::Scan);
        }
        if ctx.egui_wants_keyboard_input() || self.rows.is_empty() {
            return;
        }
        if hit(Modifiers::NONE, Key::F2) || hit(Modifiers::NONE, Key::Enter) {
            self.begin_edit(self.cursor.0, self.cursor.1);
        }
        if hit(Modifiers::NONE, Key::F3) {
            self.move_row(false);
        }
        if hit(Modifiers::NONE, Key::F4) {
            self.move_row(true);
        }
        if hit(Modifiers::COMMAND, Key::G) {
            self.open_editor(self.cursor.0, 0);
        }
        if hit(Modifiers::COMMAND, Key::L) {
            self.look_up(ctx, self.cursor.0);
        }
        if hit(Modifiers::COMMAND, Key::P) {
            self.dialog = Some(Dialog::Properties(self.cursor.0));
        }
        if hit(Modifiers::COMMAND, Key::O) {
            if let Some(p) = self.rows.get(self.cursor.0).map(|r| r.data.path.clone()) {
                open_external(self, &p);
            }
        }
        if hit(Modifiers::COMMAND, Key::Delete) {
            self.remove_rows();
        }
        if hit(Modifiers::COMMAND, Key::A) {
            self.selected = (0..self.rows.len()).collect();
        }
        for (key, how) in [(Key::H, 0), (Key::N, 1), (Key::I, 2)] {
            if hit(Modifiers::COMMAND, key) {
                self.skip_all(how);
            }
        }
        let (row, col) = self.cursor;
        let last = self.rows.len() - 1;
        let mut to = None;
        for (key, target) in [
            (Key::ArrowUp, row.saturating_sub(1)),
            (Key::ArrowDown, row + 1),
            (Key::PageUp, row.saturating_sub(20)),
            (Key::PageDown, row + 20),
            (Key::Home, 0),
            (Key::End, last),
        ] {
            for m in [Modifiers::SHIFT, Modifiers::NONE] {
                if hit(m, key) {
                    to = Some((target.min(last), m.shift));
                }
            }
        }
        if let Some((r, extend)) = to {
            if !extend {
                self.anchor = r;
            }
            self.selected = (r.min(self.anchor)..=r.max(self.anchor)).collect();
            self.cursor.0 = r;
            self.scroll_to = Some(r);
        }
        if hit(Modifiers::NONE, Key::ArrowLeft) {
            self.cursor.1 = col.saturating_sub(1);
        }
        if hit(Modifiers::NONE, Key::ArrowRight) {
            self.cursor.1 = (col + 1).min(self.s.columns.len().saturating_sub(1));
        }
    }

    /// 0 skips every row, 1 none, 2 turns the choice around.
    pub fn skip_all(&mut self, how: u8) {
        for r in &mut self.rows {
            r.skip = match how {
                0 => true,
                1 => false,
                _ => !r.skip,
            };
        }
        self.number_rows();
    }
}
