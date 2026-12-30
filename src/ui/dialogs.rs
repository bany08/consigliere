//! Smaller windows: options, workflow, columns, conversion, import and questions.

use eframe::egui::{self, RichText, Ui};

use super::colors;
use super::{caption, pick_folder};
use crate::app::{App, ConvertState, Dialog, PreviewLine, What};
use crate::convert::{self, SourceAfter, Tool};
use crate::fields::{self, FIELDS};
use crate::i18n::tr;
use crate::settings::Column;
use crate::tags::{Id3Version, TAG_NAMES};
use crate::text::{self, Case, Illegal, PadRules, SplitMode, Step, Task};
use crate::vars;

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut open = true;
        let (title, size) = match &d {
            Dialog::Options(_) => (tr("Einstellungen", "Options"), [620.0, 460.0]),
            Dialog::Workflow => (tr("Texte aufräumen", "Workflow"), [600.0, 460.0]),
            Dialog::Variables => (tr("Platzhalter", "Placeholders"), [520.0, 520.0]),
            Dialog::Columns => (tr("Spalten", "Columns"), [380.0, 520.0]),
            Dialog::Log => (tr("Protokoll", "Log"), [680.0, 380.0]),
            Dialog::About => (tr("Über Consigliere", "About Consigliere"), [400.0, 170.0]),
            Dialog::Convert(_) => (tr("Umwandeln", "Convert"), [600.0, 480.0]),
            Dialog::RemoveTags(_) => (tr("Tags entfernen", "Remove tags"), [360.0, 240.0]),
            Dialog::Preview { .. } => (tr("Vorschau der Änderungen", "Preview of the changes"), [860.0, 520.0]),
            Dialog::Import { .. } => (tr("Tabelle einlesen", "Import table"), [560.0, 460.0]),
            Dialog::Lookup(_) => (tr("Zum Lied nachschlagen", "Look up the song"), [940.0, 620.0]),
            Dialog::Check(_) => (tr("Angaben suchen und prüfen", "Find and check details"), [(ctx.content_rect().width() - 40.0).clamp(700.0, 1240.0), 640.0]),
            Dialog::Claude(_) => (tr("Mit Claude verbinden", "Connect Claude"), [600.0, 470.0]),
            Dialog::Properties(_) => (tr("Eigenschaften", "Properties"), [480.0, 380.0]),
            Dialog::Confirm { .. } => (tr("Bitte bestätigen", "Please confirm"), [420.0, 130.0]),
        };
        let mut keep = true;
        egui::Window::new(title)
            .id(egui::Id::unique(("dialog", std::mem::discriminant(&d))))
            .open(&mut open)
            .collapsible(false)
            .default_size(size)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                keep = match &mut d {
                    Dialog::Options(tab) => self.options(ui, tab),
                    Dialog::Workflow => self.workflow(ui),
                    Dialog::Variables => variables(ui),
                    Dialog::Columns => self.columns(ui),
                    Dialog::Log => self.log_view(ui),
                    Dialog::About => about(ui),
                    Dialog::Convert(c) => self.convert_view(ui, c),
                    Dialog::RemoveTags(which) => self.remove_tags(ui, which),
                    Dialog::Preview { lines, what } => self.preview(ui, lines, *what),
                    Dialog::Import { head, rows, map } => self.import_view(ui, head, rows, map),
                    Dialog::Lookup(l) => self.lookup_view(ui, l),
                    Dialog::Check(v) => self.check_view(ui, v),
                    Dialog::Claude(_) => super::check::connect(ui),
                    Dialog::Properties(row) => self.properties(ui, *row),
                    Dialog::Confirm { text, yes } => {
                        ui.add(egui::Label::new(text.as_str()).wrap());
                        ui.add_space(8.0);
                        let mut stay = true;
                        ui.horizontal(|ui| {
                            if ui.button(tr("Ja", "Yes")).clicked() {
                                let a = yes.clone();
                                self.confirmed(ui.ctx(), a);
                                stay = false;
                            }
                            if ui.button(tr("Nein", "No")).clicked() {
                                stay = false;
                            }
                        });
                        stay
                    }
                };
            });
        match (&mut self.dialog, d) {
            (None, d) if keep && open => self.dialog = Some(d),
            (None, Dialog::Lookup(l)) => self.dialog = l.back.map(Dialog::Check),
            (None, Dialog::Claude(back)) => self.dialog = back.map(Dialog::Check),
            // On to the next song.
            (Some(Dialog::Lookup(new)), Dialog::Lookup(old)) => new.back = old.back,
            _ => {}
        }
    }

    fn log_view(&mut self, ui: &mut Ui) -> bool {
        self.log_unread = false;
        ui.horizontal(|ui| {
            if ui.button(tr("Kopieren", "Copy")).clicked() {
                ui.ctx().copy_text(self.log.join("\n"));
            }
            if ui.button(tr("Leeren", "Clear")).clicked() {
                self.log.clear();
            }
        });
        egui::ScrollArea::both().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            if self.log.is_empty() {
                ui.label(tr("Keine Meldungen.", "No messages."));
            }
            for l in &self.log {
                ui.add(egui::Label::new(l).extend().selectable(true));
            }
        });
        true
    }

    fn properties(&mut self, ui: &mut Ui, row: usize) -> bool {
        let Some(r) = self.rows.get(row) else { return false };
        let d = &r.data;
        let (date, time) = text::date_time(d.modified);
        egui::Grid::new("properties").num_columns(2).striped(true).show(ui, |ui| {
            for (a, b) in [
                (tr("Datei", "File"), d.path.to_string_lossy().into_owned()),
                (tr("Dauer", "Duration"), text::duration(d.audio.ms)),
                ("Bitrate", format!("{} kbit/s{}", d.audio.bitrate, if d.audio.vbr { " VBR" } else { "" })),
                (tr("Abtastrate", "Sample rate"), format!("{} Hz", d.audio.samplerate)),
                (tr("Kanäle", "Channel mode"), d.audio.mode.clone()),
                ("Encoder", d.audio.encoder.clone()),
                (tr("Dateigröße", "File size"), text::thousands(d.size)),
                (tr("Größe der Tags", "Tag size"), text::thousands(d.tag_size)),
                (tr("Geändert (UTC)", "Modified (UTC)"), format!("{date} {time}")),
                (tr("Vorhandene Tags", "Tags in the file"), self.cell_text(r, &Column::Tags)),
                (tr("Bilder", "Pictures"), d.pictures.to_string()),
            ] {
                ui.label(a);
                ui.add(egui::Label::new(b).wrap().selectable(true));
                ui.end_row();
            }
        });
        true
    }

    fn columns(&mut self, ui: &mut Ui) -> bool {
        self.finish_edit();
        ui.label(tr("Angekreuzte Spalten erscheinen in dieser Reihenfolge.", "Checked columns appear in this order."));
        let mut rest = Column::all();
        rest.retain(|c| !self.s.columns.contains(c));
        let mut change = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let n = self.s.columns.len();
            for (i, c) in self.s.columns.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.add_enabled(i > 0, egui::Button::new("⏶").small()).clicked() {
                        change = Some((i, i as i32 - 1));
                    }
                    if ui.add_enabled(i + 1 < n, egui::Button::new("⏷").small()).clicked() {
                        change = Some((i, i as i32 + 1));
                    }
                    let mut on = true;
                    if ui.checkbox(&mut on, c.title()).clicked() && n > 1 {
                        change = Some((i, -1));
                    }
                });
            }
            ui.separator();
            for c in rest {
                let mut on = false;
                if ui.checkbox(&mut on, c.title()).clicked() {
                    self.s.columns.push(c);
                    self.sort = None;
                }
            }
        });
        if let Some((i, to)) = change {
            if to < 0 {
                self.s.columns.remove(i);
            } else {
                self.s.columns.swap(i, to as usize);
            }
            self.sort = None;
            self.cursor.1 = 0;
        }
        true
    }

    fn remove_tags(&mut self, ui: &mut Ui, which: &mut [bool; 6]) -> bool {
        let n = self.active().len();
        ui.label(format!("{} {n} {}", tr("Entfernen aus", "Remove from"), tr("Dateien:", "files:")));
        for (on, name) in which.iter_mut().zip(TAG_NAMES) {
            ui.checkbox(on, name);
        }
        ui.label(RichText::new(tr("„Rückgängig“ geht, bis das Programm beendet wird.", "\"Undo\" works until the program is closed.")).weak());
        let mut stay = true;
        ui.horizontal(|ui| {
            let ready = which.contains(&true) && n > 0 && !self.busy();
            if ui.add_enabled(ready, egui::Button::new(tr("Entfernen", "Remove"))).clicked() {
                let which = *which;
                self.each_file(ui.ctx(), tr("Dateien aktualisieren", "Updating files"), move |p, ws| crate::tags::remove_tags(p, which, ws));
                stay = false;
            }
            if ui.button(tr("Abbrechen", "Cancel")).clicked() {
                stay = false;
            }
        });
        stay
    }

    fn preview(&mut self, ui: &mut Ui, lines: &mut Vec<PreviewLine>, what: What) -> bool {
        use egui_extras::{Column as Width, TableBuilder};
        let mut stay = true;
        let files = lines.chunk_by(|a, b| a.path == b.path).count();
        ui.label(format!("{} {} {files} {}", lines.len(), tr("Änderungen in", "changes in"), tr("Dateien. Noch ist nichts gespeichert.", "files. Nothing is saved yet.")));
        egui::Panel::bottom("preview buttons").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.busy(), egui::Button::new(tr("💾 Speichern", "💾 Save"))).clicked() {
                    // The list can be changed while this window is open.
                    let now = self.preview_lines(what);
                    if now == *lines {
                        self.save(ui.ctx(), what);
                        stay = false;
                    } else {
                        *lines = now;
                        self.status = tr("Die Liste hat sich geändert. Bitte die Vorschau noch einmal prüfen.", "The list has changed. Please check the preview again.").into();
                    }
                }
                if ui.button(tr("Abbrechen", "Cancel")).clicked() {
                    stay = false;
                }
                ui.checkbox(&mut self.s.preview, tr("Bei mehreren Dateien immer zeigen", "Always show for several files"));
            });
        });
        let w = ui.available_width();
        TableBuilder::new(ui)
            .striped(true)
            .auto_shrink(false)
            .column(Width::initial(w * 0.27).clip(true).resizable(true))
            .column(Width::initial(w * 0.15).clip(true).resizable(true))
            .column(Width::initial(w * 0.26).clip(true).resizable(true))
            .column(Width::remainder().clip(true))
            .header(20.0, |mut h| {
                for t in [tr("Datei", "File"), tr("Feld", "Field"), tr("Bisher", "Before"), tr("Neu", "New")] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(19.0, lines.len(), |mut row| {
                    let i = row.index();
                    let l = &lines[i];
                    let first = i == 0 || lines[i - 1].path != l.path;
                    let file = if first { l.path.file_name().unwrap_or_default().to_string_lossy().into_owned() } else { String::new() };
                    let new = if l.new.is_empty() { RichText::new(tr("(leer)", "(empty)")).color(colors::bad()) } else { RichText::new(&l.new).strong() };
                    for t in [RichText::new(file), RichText::new(&l.field), RichText::new(&l.old).weak(), new] {
                        row.col(|ui| {
                            ui.add(egui::Label::new(t).truncate());
                        });
                    }
                });
            });
        stay
    }

    fn import_view(&mut self, ui: &mut Ui, head: &[String], rows: &[Vec<String>], map: &mut [Option<usize>]) -> bool {
        ui.label(format!("{} {}", rows.len(), tr("Zeilen. Welche Spalte gehört zu welchem Feld?", "rows. Which column belongs to which field?")));
        let mut stay = true;
        egui::Panel::bottom("import buttons").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button(tr("In die Liste übernehmen", "Put into the list")).clicked() {
                    self.import_csv(head, rows, map);
                    stay = false;
                }
                if ui.button(tr("Abbrechen", "Cancel")).clicked() {
                    stay = false;
                }
            });
        });
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Grid::new("import").num_columns(3).striped(true).show(ui, |ui| {
                for (i, (h, m)) in head.iter().zip(map).enumerate() {
                    ui.label(RichText::new(h).strong());
                    let name = m.map_or(tr("– nicht übernehmen –", "– ignore –"), |f| FIELDS[f].name());
                    egui::ComboBox::from_id_salt(("map", i)).selected_text(name).show_ui(ui, |ui| {
                        ui.selectable_value(m, None, tr("– nicht übernehmen –", "– ignore –"));
                        for (k, f) in FIELDS.iter().enumerate() {
                            ui.selectable_value(m, Some(k), f.name());
                        }
                    });
                    ui.add(egui::Label::new(rows.first().and_then(|r| r.get(i)).map_or("", String::as_str)).truncate());
                    ui.end_row();
                }
            });
        });
        stay
    }

    fn convert_view(&mut self, ui: &mut Ui, c: &mut ConvertState) -> bool {
        let busy = self.busy();
        c.preset = c.preset.min(self.s.presets.len().saturating_sub(1));
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                let name = self.s.presets.get(c.preset).map_or("", |p| p.name.as_str());
                egui::ComboBox::from_id_salt("preset").width(300.0).selected_text(name).show_ui(ui, |ui| {
                    for (i, p) in self.s.presets.iter().enumerate() {
                        ui.selectable_value(&mut c.preset, i, &p.name);
                    }
                });
                ui.toggle_value(&mut c.edit, tr("✏ Anpassen", "✏ Edit"));
            });
            if c.edit {
                self.edit_preset(ui, c);
            }
            ui.columns(2, |ui| {
                caption(&mut ui[0], tr("Alte Dateien", "Source files"));
                for (v, name) in [
                    (SourceAfter::Leave, tr("liegen lassen", "leave them alone")),
                    (SourceAfter::PrefixBitrate, tr("umbenennen, Bitrate voran", "rename, prefix with bitrate")),
                    (SourceAfter::SuffixBitrate, tr("umbenennen, Bitrate dahinter", "rename, suffix with bitrate")),
                    (SourceAfter::Delete, tr("in den Papierkorb", "move to trash")),
                ] {
                    ui[0].radio_value(&mut self.s.source_after, v, name);
                }
                caption(&mut ui[1], tr("Neue Dateien", "New files"));
                if ui[1].radio(c.folder.is_none(), tr("neben die alten", "same as source")).clicked() {
                    c.folder = None;
                }
                let label = c.folder.as_ref().map_or(tr("in einen Ordner …", "into a folder …").to_string(), |f| f.to_string_lossy().into_owned());
                if ui[1].radio(c.folder.is_some(), label).clicked() {
                    if let Some(p) = pick_folder(&self.s.folder) {
                        c.folder = Some(p);
                    }
                }
            });
        });
        let missing = self.s.presets.get(c.preset).map(|p| convert::missing(p.tool)).unwrap_or_default();
        if !missing.is_empty() {
            let t = tr("Dafür fehlt auf diesem Rechner:", "Missing on this computer:");
            ui.label(RichText::new(format!("{t} {}", missing.join(", "))).color(colors::bad()));
        }
        ui.separator();
        ui.horizontal(|ui| {
            let ready = !busy && missing.is_empty() && !c.queue.is_empty();
            if ui.add_enabled(ready, egui::Button::new(format!("▶ {} ({})", tr("Starten", "Start"), c.queue.len()))).clicked() {
                let preset = self.s.presets[c.preset].clone();
                c.log.clear();
                self.convert(ui.ctx(), preset, c.folder.clone(), c.queue.clone());
            }
            if let Some(j) = &self.job {
                let part = if j.total > 0 { c.log.len() as f32 / j.total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(part).desired_width(220.0).text(format!("{} / {}", c.log.len(), j.total)));
                if ui.button(tr("Abbrechen", "Abort")).clicked() {
                    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for p in &c.queue {
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                match c.log.iter().find(|(q, _)| q == p) {
                    Some((_, Ok(new))) => ui.label(RichText::new(format!("✔ {name} → {}", new.file_name().unwrap_or_default().to_string_lossy())).color(colors::good())),
                    Some((_, Err(e))) => ui.label(RichText::new(format!("✖ {name}: {e}")).color(colors::bad())),
                    None => ui.label(name),
                };
            }
        });
        true
    }

    fn edit_preset(&mut self, ui: &mut Ui, c: &mut ConvertState) {
        let Some(p) = self.s.presets.get_mut(c.preset) else { return };
        egui::Grid::new("preset").num_columns(2).show(ui, |ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(320.0));
            ui.end_row();
            ui.label("Encoder");
            egui::ComboBox::from_id_salt("tool").selected_text(p.tool.label()).show_ui(ui, |ui| {
                for t in [Tool::Lame, Tool::Oggenc, Tool::Mpcenc, Tool::Wav] {
                    ui.selectable_value(&mut p.tool, t, t.label());
                }
            });
            ui.end_row();
            ui.label(tr("Optionen", "Options"));
            ui.add(egui::TextEdit::singleline(&mut p.options).desired_width(320.0));
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button(tr("Als neue Einstellung", "Save as new")).clicked() {
                let mut new = self.s.presets[c.preset].clone();
                new.name += " (2)";
                self.s.presets.push(new);
                c.preset = self.s.presets.len() - 1;
            }
            if self.s.presets.len() > 1 && ui.button(tr("Löschen", "Delete")).clicked() {
                self.s.presets.remove(c.preset);
                c.preset = 0;
            }
        });
    }

    fn workflow(&mut self, ui: &mut Ui) -> bool {
        let clips = self.page == crate::app::Page::Clips;
        let hint = if clips {
            tr(
                "Diese Regeln laufen von oben nach unten über die gewählten Felder der angekreuzten Lieder. Dieselben Regeln gelten unter „Bearbeiten“.",
                "These steps run from top to bottom on the chosen fields of the checked songs. The same steps are used under \"Edit\".",
            )
        } else {
            tr(
                "Diese Regeln laufen bei „Übernehmen“ (F5) von oben nach unten über die gewählten Felder.",
                "\"Apply\" (F5) runs these steps from top to bottom on the chosen fields.",
            )
        };
        ui.add(egui::Label::new(hint).wrap());
        if clips {
            // On this page nothing else runs them.
            egui::Panel::bottom("tidy checked").show(ui, |ui| {
                ui.add_space(4.0);
                let rows = self.checked();
                let ready = !rows.is_empty() && self.s.workflow.iter().any(|t| t.active) && !self.busy();
                let button = egui::Button::new(format!("▶ {} ({})", tr("Auf angekreuzte Lieder anwenden", "Apply to checked songs"), rows.len()));
                if ui.add_enabled(ready, button).on_disabled_hover_text(tr("Nötig sind eine eingeschaltete Regel und ein angekreuztes Lied", "This needs a step that is switched on and a checked song")).clicked() {
                    self.tidy_rows(&rows);
                }
                if !self.status.is_empty() {
                    ui.label(RichText::new(&self.status).weak());
                }
            });
        }
        ui.horizontal(|ui| {
            for step in [Step::Matrix { table: String::new() }, Step::Case { case: Case::Proper }, Step::Parenthesis { pair: "()".into() }, Step::Range { from: 1, len: 1 }] {
                if ui.button(format!("➕ {}", step.name())).clicked() {
                    self.s.workflow.push(Task { active: true, step, fields: Vec::new() });
                }
            }
        });
        ui.separator();
        let mut remove = None;
        let mut swap = None;
        let n = self.s.workflow.len();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (i, t) in self.s.workflow.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut t.active, RichText::new(t.step.name()).strong());
                        fields_menu(ui, &mut t.fields);
                        if ui.add_enabled(i > 0, egui::Button::new("⏶").small()).clicked() {
                            swap = Some((i, i - 1));
                        }
                        if ui.add_enabled(i + 1 < n, egui::Button::new("⏷").small()).clicked() {
                            swap = Some((i, i + 1));
                        }
                        if ui.small_button("✖").clicked() {
                            remove = Some(i);
                        }
                    });
                    ui.indent("step", |ui| match &mut t.step {
                        Step::Matrix { table } => {
                            ui.label(tr("Eine Ersetzung je Zeile: alt;neu", "One replacement per line: old;new"));
                            ui.add(egui::TextEdit::multiline(table).desired_rows(3).desired_width(260.0).code_editor());
                        }
                        Step::Case { case } => {
                            egui::ComboBox::from_id_salt("case").width(180.0).selected_text(case.name()).show_ui(ui, |ui| {
                                for c in Case::ALL {
                                    ui.selectable_value(case, c, c.name());
                                }
                            });
                        }
                        Step::Parenthesis { pair } => {
                            ui.horizontal(|ui| {
                                for p in ["()", "[]", "{}"] {
                                    ui.radio_value(pair, p.to_string(), p);
                                }
                            });
                        }
                        Step::Range { from, len } => {
                            ui.horizontal(|ui| {
                                ui.label(tr("ab Zeichen", "from character"));
                                ui.add(egui::DragValue::new(from).range(1..=500));
                                ui.label(tr("Anzahl (0 = bis zum Ende)", "count (0 = to the end)"));
                                ui.add(egui::DragValue::new(len).range(0..=500));
                            });
                        }
                    });
                });
                ui.separator();
            }
        });
        if let Some((a, b)) = swap {
            self.s.workflow.swap(a, b);
        }
        if let Some(i) = remove {
            self.s.workflow.remove(i);
        }
        true
    }

    fn options(&mut self, ui: &mut Ui, tab: &mut usize) -> bool {
        ui.horizontal(|ui| {
            for (i, t) in [
                tr("Dateinamen", "Filenames"),
                tr("Schreibweise", "Case"),
                tr("Zerlegen", "Splitting"),
                "Tags",
                tr("Listen & Farben", "Lists & colours"),
                "Online",
            ]
            .into_iter()
            .enumerate()
            {
                ui.selectable_value(tab, i, t);
            }
        });
        ui.separator();
        let s = &mut self.s;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match tab {
            0 => {
                caption(ui, tr("Zeichen, die in Dateinamen verboten sind", "Characters that are not allowed in names"));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut s.illegal.how, Illegal::Remove, tr("entfernen", "remove"));
                    ui.radio_value(&mut s.illegal.how, Illegal::Space, tr("durch Leerzeichen ersetzen", "replace with space"));
                    ui.radio_value(&mut s.illegal.how, Illegal::Replace, tr("ersetzen durch", "replace with"));
                    ui.add(egui::TextEdit::singleline(&mut s.illegal.with).desired_width(40.0));
                });
                ui.checkbox(&mut s.lower_extension, tr("Dateiendung immer klein", "Extension always lower case"));
                caption(ui, tr("Track- und Disc-Nummer im Dateinamen", "Track and disc number in filenames"));
                padding(ui, "name", &mut s.pad_name);
                caption(ui, tr("Zähler %#%", "Counter %#%"));
                ui.horizontal(|ui| {
                    ui.label(tr("beginnt bei", "starts at"));
                    ui.add(egui::DragValue::new(&mut s.counter_start).range(0..=99999));
                    ui.label(tr("Stellen", "digits"));
                    let mut digits = s.counter_width + 1;
                    ui.add(egui::DragValue::new(&mut digits).range(1..=6));
                    s.counter_width = digits - 1;
                    ui.checkbox(&mut s.counter_per_folder, tr("je Ordner neu", "restart per folder"));
                });
            }
            1 => {
                let c = &mut s.case;
                for (name, v, rows) in [
                    (tr("Trennzeichen zwischen Wörtern", "Word separators"), &mut c.separators, 1),
                    (tr("Immer klein", "Always lower case"), &mut c.lower, 2),
                    (tr("Immer GROSS", "Always upper case"), &mut c.upper, 3),
                    (tr("Ausnahmen, eine je Zeile: alt;neu", "Exceptions, one per line: old;new"), &mut c.exceptions, 2),
                    (tr("Nach diesen Zeichen immer groß beginnen", "Always start upper case after"), &mut c.upper_after, 1),
                    (tr("Satzende", "End of sentence"), &mut c.sentence_ends, 1),
                ] {
                    caption(ui, name);
                    ui.add(egui::TextEdit::multiline(v).desired_rows(rows).desired_width(f32::INFINITY));
                }
                if ui.button(tr("Vorgaben wiederherstellen", "Restore defaults")).clicked() {
                    *c = Default::default();
                }
            }
            2 => {
                ui.add(egui::Label::new(tr("So entstehen %F1%, %F2% … aus Dateinamen und %D1%, %D2% … aus Ordnernamen.", "This is how %F1%, %F2% … come from filenames and %D1%, %D2% … from folder names.")).wrap());
                ui.radio_value(&mut s.split.mode, SplitMode::Combined, tr("Erst Masken, sonst Trennzeichen", "Masks first, then separators"));
                ui.radio_value(&mut s.split.mode, SplitMode::Masks, tr("Nur Masken", "Masks only"));
                ui.radio_value(&mut s.split.mode, SplitMode::Separators, tr("Nur Trennzeichen", "Separators only"));
                caption(ui, tr("Masken, eine je Zeile; # steht für einen Teil", "Masks, one per line; # stands for a part"));
                ui.add(egui::TextEdit::multiline(&mut s.split.masks).desired_rows(4));
                caption(ui, tr("Trennzeichen", "Separators"));
                ui.text_edit_singleline(&mut s.split.separators);
                ui.checkbox(&mut s.split.join_repeated, tr("Mehrere hintereinander zählen als eines", "Treat consecutive separators as one"));
                ui.separator();
                caption(ui, tr("Probe mit der gewählten Datei", "Test with the selected file"));
                if let Some(r) = self.rows.get(self.cursor.0) {
                    for (i, p) in text::split(&vars::stem(&r.data.path), &s.split).iter().enumerate() {
                        ui.label(format!("%F{}% = {p}", i + 1));
                    }
                }
            }
            3 => {
                caption(ui, tr("MP3 und AAC speichern mit", "MP3 and AAC are saved with"));
                ui.radio_value(&mut s.id3_version, Id3Version::V23, tr("ID3v2.3 (UTF-16), passt für fast alle Geräte", "ID3v2.3 (UTF-16), fits almost every device"));
                ui.radio_value(&mut s.id3_version, Id3Version::V24, "ID3v2.4 (UTF-8)");
                caption(ui, tr("Alte Tags in MP3 und AAC (ID3v1, APEv2)", "Old tags in MP3 and AAC (ID3v1, APEv2)"));
                ui.radio_value(&mut s.remove_old_tags, false, tr("vorhandene beim Speichern mitführen", "keep existing ones in step when saving"));
                ui.radio_value(&mut s.remove_old_tags, true, tr("beim Speichern entfernen, Inhalt und ReplayGain vorher übernehmen", "remove when saving, after taking over content and ReplayGain"));
                caption(ui, tr("Titelbilder", "Covers"));
                ui.horizontal(|ui| {
                    ui.label(tr("Neue Titelbilder als JPEG, höchstens", "New covers as JPEG, at most"));
                    ui.add(egui::DragValue::new(&mut s.cover_max).range(100..=5000).suffix(" px"));
                    ui.label(tr("breit und hoch", "wide and high"));
                });
                ui.checkbox(&mut s.cover_file, tr("Zusätzlich cover.jpg in den Albumordner schreiben", "Also write cover.jpg to the album folder"));
                caption(ui, tr("Speichern", "Saving"));
                ui.checkbox(&mut s.preview, tr("Vorschau zeigen, wenn mehrere Dateien geändert werden", "Show a preview when several files are changed"));
                ui.horizontal(|ui| {
                    ui.label(tr("Luft hinter ID3v2", "Padding after ID3v2"));
                    ui.add(egui::DragValue::new(&mut s.padding).range(0..=1_000_000).suffix(" Byte"));
                });
                ui.checkbox(&mut s.keep_date, tr("Dateidatum behalten", "Keep file date"));
                caption(ui, tr("Track- und Disc-Nummer in den Tags", "Track and disc number in tags"));
                padding(ui, "tags", &mut s.pad_tags);
                caption(ui, tr("Eigene Genres, eines je Zeile", "Own genres, one per line"));
                let mut g = s.genres.join("\n");
                if ui.add(egui::TextEdit::multiline(&mut g).desired_rows(4)).changed() {
                    s.genres = g.split('\n').map(str::to_string).collect();
                }
            }
            4 => {
                caption(ui, tr("Text in Playlists", "Text in playlists"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut s.playlist_label).desired_width(300.0));
                    super::variable_menu(ui, &mut s.playlist_label);
                });
                ui.checkbox(&mut s.playlist_extended, tr("Titel und Dauer in M3U schreiben", "Write title and duration to M3U"));
                ui.checkbox(&mut s.playlist_relative, tr("Pfade relativ zur Playlist", "Paths relative to the playlist"));
                caption(ui, tr("Farben nach Bitrate", "Colours by bitrate"));
                ui.horizontal(|ui| {
                    ui.label(tr("niedrig unter", "low below"));
                    ui.add(egui::DragValue::new(&mut s.low_bitrate).range(0..=2000));
                    ui.label(tr("hoch über", "high above"));
                    ui.add(egui::DragValue::new(&mut s.high_bitrate).range(0..=2000));
                });
            }
            _ => {
                ui.add(egui::Label::new(tr("Gesucht wird bei MusicBrainz, Titelbilder kommen vom Cover Art Archive, Artikel über Lieder von Wikipedia. Übertragen werden nur die Suchwörter.", "Searches use MusicBrainz, covers come from the Cover Art Archive, articles about songs from Wikipedia. Only the search words are sent.")).wrap());
                egui::Grid::new("online options").num_columns(2).show(ui, |ui| {
                    ui.label(tr("Höchstens Treffer", "Maximum matches"));
                    ui.add(egui::DragValue::new(&mut s.mb_limit).range(1..=100));
                    ui.end_row();
                    ui.label(tr("Mindestens Übereinstimmung", "Minimum relevance"));
                    ui.add(egui::DragValue::new(&mut s.mb_score).range(0..=100).suffix(" %"));
                    ui.end_row();
                    ui.label(tr("Warnen, wenn die Dauer abweicht um mehr als", "Warn if duration differs by more than"));
                    ui.add(egui::DragValue::new(&mut s.mb_seconds).range(0..=60).suffix(" s"));
                    ui.end_row();
                });
            }
        });
        true
    }
}

fn padding(ui: &mut Ui, id: &str, p: &mut PadRules) {
    ui.horizontal(|ui| {
        let name = |w: u8| if w >= 5 { tr("nicht ändern", "keep").to_string() } else { format!("{:0w$}", 1, w = w as usize + 1) };
        egui::ComboBox::from_id_salt(("pad", id)).width(90.0).selected_text(name(p.width)).show_ui(ui, |ui| {
            for w in 0..=5 {
                ui.selectable_value(&mut p.width, w, name(w));
            }
        });
        ui.checkbox(&mut p.clean, tr("nur die Nummer, ohne „/Gesamtzahl“", "number only, without \"/total\""));
    });
}

fn fields_menu(ui: &mut Ui, chosen: &mut Vec<usize>) {
    let label = if chosen.is_empty() { tr("Künstler, Titel, Album …", "Artist, title, album …").to_string() } else { format!("{} {}", chosen.len(), tr("Felder", "fields")) };
    ui.menu_button(label, |ui| {
        if ui.button(tr("Übliche Felder", "Usual fields")).clicked() {
            chosen.clear();
        }
        ui.separator();
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for i in 0..fields::count() {
                let mut on = chosen.contains(&i);
                if ui.checkbox(&mut on, FIELDS[i].name()).changed() {
                    if on {
                        chosen.push(i);
                    } else {
                        chosen.retain(|c| *c != i);
                    }
                }
            }
        });
    });
}

fn variables(ui: &mut Ui) -> bool {
    ui.label(tr("Ein Klick kopiert den Platzhalter.", "Click to copy a placeholder."));
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        egui::Grid::new("variables").num_columns(2).striped(true).show(ui, |ui| {
            for (code, meaning) in vars::list() {
                if ui.button(RichText::new(&code).monospace()).clicked() {
                    ui.ctx().copy_text(code);
                }
                ui.label(meaning);
                ui.end_row();
            }
        });
    });
    true
}

fn about(ui: &mut Ui) -> bool {
    ui.label(RichText::new(format!("Consigliere {}", env!("CARGO_PKG_VERSION"))).strong());
    ui.add(
        egui::Label::new(tr(
            "Verwaltet Musikdateien: Tags bearbeiten, umbenennen, ordnen, doppelte finden, umwandeln, Ausschnitte erstellen. Für Linux, Windows und macOS.",
            "Manages music files: edit tags, rename, organise, find duplicates, convert, make excerpts. For Linux, Windows and macOS.",
        ))
        .wrap(),
    );
    true
}
