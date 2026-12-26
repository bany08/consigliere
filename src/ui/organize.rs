//! Pages for rebuilding the folder structure and for duplicates.

use std::path::PathBuf;

use eframe::egui::{self, RichText, Sense, Ui};
use egui_extras::{Column as Width, TableBuilder};

use super::colors;
use super::grid::{bitrate_color, check_mark, fill, header, tag_color};
use super::{caption, open_external, pick_folder, variable_menu};
use crate::app::{App, Confirmed, Dialog};
use crate::fields;
use crate::files::{Action, Which, MISSING};
use crate::i18n::tr;
use crate::text;

impl App {
    pub(super) fn restructure_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("restructure tools").show(ui, |ui| {
            ui.add_enabled_ui(!self.busy(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr("🔍 Vorschau erstellen", "🔍 Scan")).clicked() {
                        self.plan(&ctx);
                    }
                    let ready = !self.plans.is_empty() && self.s.restructure.root.is_dir();
                    let hint = tr("Erst Vorschau erstellen und einen Zielordner wählen", "First scan and choose a root folder");
                    if ui.add_enabled(ready, egui::Button::new(tr("💾 Ausführen", "💾 Save"))).on_disabled_hover_text(hint).clicked() {
                        let n = self.plans.iter().filter(|p| !p.leave_out).count();
                        let what = match self.s.restructure.action {
                            Action::Copy => tr("kopieren", "copy"),
                            Action::Move => tr("verschieben", "move"),
                            Action::Link => tr("verknüpfen", "link"),
                        };
                        let text = format!("{n} {} {}: {what}?", tr("Dateien nach", "files to"), self.s.restructure.root.display());
                        self.dialog = Some(Dialog::Confirm { text, yes: Confirmed::Restructure });
                    }
                    ui.separator();
                    let a = &mut self.s.restructure.action;
                    ui.selectable_value(a, Action::Copy, tr("Kopieren", "Copy"));
                    ui.selectable_value(a, Action::Move, tr("Verschieben", "Move"));
                    ui.selectable_value(a, Action::Link, tr("Verknüpfen", "Create shortcuts"));
                    ui.separator();
                    if ui.button("✖").on_hover_text(tr("Vorschau leeren", "Clear")).clicked() {
                        self.plans.clear();
                    }
                });
            });
        });
        egui::Panel::right("restructure options").resizable(true).default_size(250.0).size_range(210.0..=460.0).show(ui, |ui| self.restructure_options(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(colors::list()).inner_margin(6)).show(ui, |ui| {
            if self.plans.is_empty() {
                ui.centered_and_justified(|ui| {
                    let t = tr(
                        "„Vorschau erstellen“ zeigt hier die neuen Ordner.\nBis „Ausführen“ wird keine Datei angefasst.",
                        "\"Scan\" shows the new folders here.\nNo file is touched before \"Save\".",
                    );
                    ui.label(RichText::new(t).color(colors::faint()));
                });
                return;
            }
            self.plan_tree(ui);
        });
        self.plan_rename(&ctx);
    }

    fn restructure_options(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut root = None;
            let o = &mut self.s.restructure;
            caption(ui, tr("Unterordner, von außen nach innen", "Sub folder details"));
            let mut remove = None;
            for (i, l) in o.levels.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(l).desired_width(ui.available_width() - 62.0));
                        variable_menu(ui, l);
                        if ui.small_button("✖").clicked() {
                            remove = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove {
                o.levels.remove(i);
            }
            if ui.small_button(tr("➕ Ebene", "➕ Level")).clicked() {
                o.levels.push(String::new());
            }
            ui.add_space(6.0);
            caption(ui, tr("Zielordner", "Root folder"));
            ui.horizontal(|ui| {
                let mut text = o.root.to_string_lossy().into_owned();
                if ui.add(egui::TextEdit::singleline(&mut text).desired_width(ui.available_width() - 34.0)).changed() {
                    o.root = PathBuf::from(text);
                }
                if ui.button("🗁").clicked() {
                    root = pick_folder(if o.root.is_dir() { &o.root } else { &self.s.folder });
                }
            });
            if let Some(r) = root {
                o.root = r;
            }
            ui.add_space(4.0);
            ui.checkbox(&mut o.fix_illegal, tr("Verbotene Zeichen nach Regel behandeln", "Correct illegal characters"))
                .on_hover_text(tr("Sonst wird jedes verbotene Zeichen zu _", "Otherwise every illegal character becomes _"));
            ui.checkbox(&mut o.case_sensitive, tr("Groß/klein unterscheiden", "Case sensitive"));
            ui.checkbox(&mut o.overwrite, tr("Vorhandene Dateien ersetzen", "Overwrite existing files"))
                .on_hover_text(tr("Die ersetzte Datei kommt in den Papierkorb.", "The replaced file goes to the trash."));
            ui.checkbox(&mut o.remove_empty, tr("Leere Ordner entfernen", "Remove empty folders"));
            ui.add_space(4.0);
            caption(ui, tr("Andere Dateien mitnehmen, zum Beispiel *.jpg;\\covers", "Include other files, for example *.jpg;\\covers"));
            ui.add(egui::TextEdit::singleline(&mut o.other_files).desired_width(f32::INFINITY));
            ui.add_space(4.0);
            caption(ui, tr("Bearbeiten", "Process"));
            ui.radio_value(&mut o.which, Which::All, tr("Alle Dateien", "All files"));
            ui.radio_value(&mut o.which, Which::Correct, tr("Nur vollständige", "Correct only"));
            ui.radio_value(&mut o.which, Which::Missing, format!("{} {MISSING}", tr("Nur mit fehlenden Angaben,", "Only")));
        });
    }

    fn plan_tree(&mut self, ui: &mut Ui) {
        /// Folder with its sub folders and the plans inside it.
        #[derive(Default)]
        struct Node {
            folders: Vec<(String, Node)>,
            files: Vec<usize>,
        }
        let mut top = Node::default();
        for (i, p) in self.plans.iter().enumerate().filter(|(_, p)| !p.leave_out) {
            let mut n = &mut top;
            for f in &p.folders {
                let at = match n.folders.iter().position(|(name, _)| name == f) {
                    Some(at) => at,
                    None => {
                        n.folders.push((f.clone(), Node::default()));
                        n.folders.len() - 1
                    }
                };
                n = &mut n.folders[at].1;
            }
            n.files.push(i);
        }
        enum Do {
            Rename(Vec<String>),
            Drop(Vec<String>),
            DropFile(usize),
            Open(usize),
        }
        fn show(ui: &mut Ui, app: &App, n: &Node, path: &mut Vec<String>, todo: &mut Option<Do>) {
            for (name, child) in &n.folders {
                path.push(name.clone());
                let color = if name == "N_A" { colors::bad() } else { colors::text() };
                let r = egui::CollapsingHeader::new(RichText::new(format!("🗀 {name}")).color(color)).id_salt(&*path).default_open(path.len() < 3).show(ui, |ui| {
                    show(ui, app, child, path, todo);
                });
                r.header_response.context_menu(|ui| {
                    if ui.button(tr("Ordner umbenennen …", "Rename folder …")).clicked() {
                        *todo = Some(Do::Rename(path.clone()));
                        ui.close();
                    }
                    if ui.button(tr("Aus der Vorschau nehmen", "Remove from tree")).clicked() {
                        *todo = Some(Do::Drop(path.clone()));
                        ui.close();
                    }
                });
                path.pop();
            }
            for &i in &n.files {
                let r = ui.add(egui::Label::new(format!("♫ {}", app.plans[i].from.display())).sense(Sense::click()));
                r.context_menu(|ui| {
                    if ui.button(tr("▶ Abspielen", "▶ Play")).clicked() {
                        *todo = Some(Do::Open(i));
                        ui.close();
                    }
                    if ui.button(tr("Aus der Vorschau nehmen", "Remove from tree")).clicked() {
                        *todo = Some(Do::DropFile(i));
                        ui.close();
                    }
                });
            }
        }
        let mut todo = None;
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.spacing_mut().item_spacing.y = 1.0;
            let root = &self.s.restructure.root;
            if root.as_os_str().is_empty() {
                ui.label(RichText::new(tr("Rechts fehlt noch der Zielordner.", "Choose a root folder on the right.")).color(colors::bad()));
            } else {
                ui.label(RichText::new(root.to_string_lossy()).strong());
            }
            show(ui, self, &top, &mut Vec::new(), &mut todo);
        });
        match todo {
            Some(Do::Rename(p)) => {
                let name = p.last().cloned().unwrap_or_default();
                self.plan_name = Some((p, name));
            }
            Some(Do::Drop(p)) => self.plans.iter_mut().filter(|x| x.folders.starts_with(&p)).for_each(|x| x.leave_out = true),
            Some(Do::DropFile(i)) => self.plans[i].leave_out = true,
            Some(Do::Open(i)) => {
                let p = self.plans[i].from.clone();
                open_external(self, &p);
            }
            None => {}
        }
    }

    fn plan_rename(&mut self, ctx: &egui::Context) {
        let Some((path, mut name)) = self.plan_name.take() else { return };
        let mut done = None;
        egui::Modal::new(egui::Id::unique("rename folder")).show(ctx, |ui| {
            ui.label(tr("Neuer Ordnername", "New folder name"));
            ui.text_edit_singleline(&mut name);
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    done = Some(true);
                }
                if ui.button(tr("Abbrechen", "Cancel")).clicked() {
                    done = Some(false);
                }
            });
        });
        let clean = text::clean_name(name.trim(), &self.s.illegal);
        match done {
            Some(true) if clean.chars().any(char::is_alphanumeric) => {
                let level = path.len() - 1;
                for p in self.plans.iter_mut().filter(|p| p.folders.starts_with(&path)) {
                    p.folders[level] = clean.clone();
                }
            }
            Some(_) => {}
            None => self.plan_name = Some((path, name)),
        }
    }

    // ------------------------------------------------------------ duplicates

    pub(super) fn duplicates_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("duplicate tools").show(ui, |ui| {
            ui.add_enabled_ui(!self.busy(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr("🔍 Suchen", "🔍 Scan")).clicked() {
                        self.find_duplicates(&ctx);
                    }
                    let n = (0..self.dup.files.len()).filter(|i| self.dup.marked[*i] && !self.dup.gone.contains(i)).count();
                    ui.separator();
                    ui.add_enabled_ui(n > 0, |ui| {
                        if ui.button(format!("🗑 {} ({n})", tr("In den Papierkorb", "Move to trash"))).clicked() {
                            let text = format!("{n} {}", tr("angekreuzte Dateien in den Papierkorb legen?", "marked files: move to the trash?"));
                            self.dialog = Some(Dialog::Confirm { text, yes: Confirmed::TrashDuplicates });
                        }
                        ui.add_enabled_ui(self.dup.target.is_dir(), |ui| {
                            if ui.button(tr("Kopieren", "Copy")).clicked() {
                                self.duplicates_away(Some(Action::Copy));
                            }
                            if ui.button(tr("Verschieben", "Move")).clicked() {
                                self.duplicates_away(Some(Action::Move));
                            }
                        });
                    });
                    ui.label(tr("nach", "to"));
                    let mut text = self.dup.target.to_string_lossy().into_owned();
                    if ui.add(egui::TextEdit::singleline(&mut text).desired_width(200.0).hint_text(tr("Ordner", "Folder"))).changed() {
                        self.dup.target = text.into();
                    }
                    if ui.button("🗁").clicked() {
                        if let Some(p) = pick_folder(&self.s.folder) {
                            self.dup.target = p;
                        }
                    }
                });
            });
        });
        egui::Panel::right("duplicate options").resizable(true).default_size(240.0).size_range(200.0..=400.0).show(ui, |ui| {
            ui.add_space(4.0);
            let o = &mut self.s.duplicates;
            ui.checkbox(&mut o.names, tr("Dateinamen vergleichen", "Check filenames"));
            ui.indent("names", |ui| ui.checkbox(&mut o.names_loose, tr("auch ähnliche Namen", "similar names too")));
            ui.checkbox(&mut o.tags, tr("Künstler und Titel vergleichen", "Check artist and title"));
            ui.indent("tags", |ui| {
                ui.checkbox(&mut o.tags_loose, tr("auch ähnlich klingende", "similar sounding too"));
                ui.checkbox(&mut o.tags_aggressive, tr("auch wenn ein Titel im anderen steckt", "also if one title contains the other"));
                ui.checkbox(&mut o.same_artist, tr("nur beim selben Künstler", "only for the same artist"));
                ui.checkbox(&mut o.same_album, tr("nur beim selben Album", "only for the same album"));
            });
            ui.checkbox(&mut o.checksum, tr("Ton vergleichen (Prüfsumme)", "Compare sound (checksum)"));
            ui.horizontal(|ui| {
                ui.checkbox(&mut o.check_duration, tr("Dauer weicht höchstens ab um", "Duration differs by at most"));
                ui.add(egui::DragValue::new(&mut o.seconds).range(0..=600).suffix(" s"));
            });
            ui.add_space(8.0);
            let hint = tr("Angekreuzt ist jeweils alles außer der besten Datei: höchste Bitrate, dann größte Datei.", "Everything except the best file is marked: highest bitrate, then largest file.");
            ui.add(egui::Label::new(RichText::new(hint).weak()).wrap());
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(colors::list())).show(ui, |ui| self.duplicate_list(ui));
    }

    fn duplicate_list(&mut self, ui: &mut Ui) {
        if self.dup.groups.is_empty() {
            ui.centered_and_justified(|ui| {
                let t = tr("„Suchen“ prüft den links gewählten Ordner.", "\"Scan\" checks the folder chosen on the left.");
                ui.label(RichText::new(t).color(colors::faint()));
            });
            return;
        }
        /// A heading with its number and size, or a file.
        enum Line {
            Head(usize, usize),
            File(usize),
        }
        let lines: Vec<Line> =
            self.dup.groups.iter().enumerate().flat_map(|(n, g)| std::iter::once(Line::Head(n + 1, g.len())).chain(g.iter().map(|&i| Line::File(i)))).collect();
        let mut toggle = None;
        let mut play = None;
        let d = &self.dup;
        let base = &self.s.folder;
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(1.0, 1.0);
            let mut t = TableBuilder::new(ui).id_salt("duplicates").cell_margin(egui::Margin::ZERO).cell_layout(egui::Layout::left_to_right(egui::Align::Center)).sense(Sense::click()).auto_shrink(false).column(Width::exact(28.0));
            for w in [330.0, 130.0, 190.0, 110.0, 56.0, 56.0, 90.0, 90.0] {
                t = t.column(Width::initial(w).at_least(30.0).resizable(true).clip(true));
            }
            t.header(21.0, |mut h| {
                for name in ["", tr("Dateiname", "Filename"), tr("Künstler", "Artist"), tr("Titel", "Title"), "Album", "Bitrate", tr("Dauer", "Duration"), "Encoder", tr("Dateigröße", "File size")] {
                    h.col(|ui| header(ui, name));
                }
            })
            .body(|body| {
                body.rows(19.0, lines.len(), |mut row| match lines[row.index()] {
                    Line::Head(n, len) => {
                        row.col(|ui| {
                            ui.label("🗁");
                        });
                        row.col(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            ui.label(RichText::new(format!("{} {n}  /  {len} {}", tr("Gruppe", "File set"), tr("Dateien", "files"))).strong());
                        });
                        (0..7).for_each(|_| {
                            row.col(|_| {});
                        });
                    }
                    Line::File(i) => {
                        let f = &d.files[i];
                        let gone = d.gone.contains(&i);
                        row.col(|ui| {
                            fill(ui, colors::margin());
                            if !gone && check_mark(ui, d.marked[i]) {
                                toggle = Some(i);
                            }
                        });
                        let name = f.path.strip_prefix(base).unwrap_or(&f.path).to_string_lossy().into_owned();
                        let cells = [
                            name,
                            f.values[fields::ARTIST].clone(),
                            f.values[fields::TITLE].clone(),
                            f.values[fields::ALBUM].clone(),
                            format!("{}{}", f.audio.bitrate, if f.audio.vbr { "~" } else { "" }),
                            text::duration(f.audio.ms),
                            f.audio.encoder.clone(),
                            text::thousands(f.size),
                        ];
                        for (n, c) in cells.into_iter().enumerate() {
                            let (_, r) = row.col(|ui| {
                                fill(ui, if n == 0 { bitrate_color(f.audio.bitrate, &self.s) } else { tag_color(&f.tags) });
                                ui.add_space(4.0);
                                let mut t = RichText::new(c).size(12.5);
                                if gone {
                                    t = t.strikethrough().color(colors::faint());
                                }
                                ui.add(egui::Label::new(t).truncate().selectable(false).sense(Sense::hover()));
                            });
                            if r.double_clicked() && !gone {
                                play = Some(f.path.clone());
                            }
                        }
                    }
                });
            });
        });
        if let Some(i) = toggle {
            self.dup.marked[i] = !self.dup.marked[i];
        }
        if let Some(p) = play {
            open_external(self, &p);
        }
    }
}
