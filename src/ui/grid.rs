//! The list of files in the middle.

use std::collections::BTreeSet;

use eframe::egui::{self, Align, Color32, Key, Label, RichText, Sense, Ui};
use egui_extras::{Column as Width, TableBuilder};

use super::colors;
use super::{open_external};
use crate::app::{App, Confirmed, Dialog, Row};
use crate::i18n::tr;
use crate::settings::{Column, Settings};
use crate::text::Case;

const ROW_HEIGHT: f32 = 19.0;

pub fn bitrate_color(kbit: u32, s: &Settings) -> Color32 {
    colors::tint(if kbit < s.low_bitrate {
        0xbea7a3
    } else if kbit > s.high_bitrate {
        0x83545c
    } else {
        0x93b9ce
    })
}

pub fn tag_color(tags: &[bool; 6]) -> Color32 {
    match tags {
        [true, _, true, ..] => colors::tint(0x46753e),
        [true, ..] => colors::tint(0x70b5bc),
        [_, _, true, ..] => colors::tint(0x75954a),
        [_, _, _, true, ..] => colors::tint(0xb3d0a4),
        [_, _, _, _, true, _] => colors::tint(0x527c9e),
        [_, _, _, _, _, true] => colors::tint(0x75a688),
        _ => colors::list(),
    }
}

enum Act {
    Click(usize, usize),
    Focus(usize, usize),
    Edit(usize, usize),
    Skip(usize),
    Sort(usize),
    SkipAll(u8),
    Editor(usize),
    LookUp(usize),
    Check,
    Properties(usize),
    Open(usize, bool),
    Case(Case),
    Fill,
    Revert,
    Remove,
    Trash,
    KeepEdit(bool),
    DropEdit,
}

impl App {
    pub(super) fn grid(&mut self, ui: &mut Ui) {
        if self.rows.is_empty() {
            let nothing = self.nothing_fits();
            ui.centered_and_justified(|ui| {
                let text = if self.busy() {
                    tr("Dateien werden gelesen …", "Reading files …")
                } else if let Some(why) = &nothing {
                    why
                } else if !self.s.sub_folders {
                    tr(
                        "Direkt in diesem Ordner sind keine Musikdateien.\nLinks unten schließt „Unterordner“ auch die Ordner darunter ein.",
                        "No music files directly in this folder.\n\"Sub folders\" at the lower left includes the folders below.",
                    )
                } else {
                    tr(
                        "Hier sind keine Musikdateien.\nLinks einen Ordner anklicken oder Dateien in dieses Fenster ziehen.",
                        "No music files here.\nClick a folder on the left or drop files into this window.",
                    )
                };
                ui.label(RichText::new(text).color(colors::faint()));
            });
            return;
        }
        let cols = self.s.columns.clone();
        let busy = self.busy();
        let mut editing = self.editing.take();
        let focus = std::mem::take(&mut self.focus_edit);
        let scroll = self.scroll_to.take();
        let mut acts: Vec<Act> = Vec::new();
        let app: &App = self;

        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(1.0, 1.0);
            ui.painter().rect_filled(ui.max_rect(), 0.0, colors::list());
            let mut table = TableBuilder::new(ui).id_salt(("grid", cols.len())).cell_margin(egui::Margin::ZERO).cell_layout(egui::Layout::left_to_right(egui::Align::Center)).striped(false).sense(Sense::click()).auto_shrink(false).column(Width::exact(38.0));
            for c in &cols {
                table = table.column(Width::initial(c.width()).range(26.0..=900.0).resizable(true).clip(true));
            }
            if let Some(r) = scroll {
                table = table.scroll_to_row(r, None);
            }
            table
                .header(21.0, |mut h| {
                    h.col(|ui| header(ui, "#"));
                    for (n, c) in cols.iter().enumerate() {
                        let arrow = match app.sort {
                            Some((s, up)) if s == n => if up { " ⏶" } else { " ⏷" },
                            _ => "",
                        };
                        let (_, r) = h.col(|ui| header(ui, &format!("{}{arrow}", c.title())));
                        if r.clicked() {
                            acts.push(Act::Sort(n));
                        }
                    }
                })
                .body(|body| {
                    body.rows(ROW_HEIGHT, app.rows.len(), |mut line| {
                        let i = line.index();
                        let row = &app.rows[i];
                        let selected = app.selected.contains(&i);
                        let back = if app.s.color_by_bitrate { bitrate_color(row.data.audio.bitrate, &app.s) } else { tag_color(&row.data.tags) };
                        line.col(|ui| {
                            fill(ui, colors::margin());
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(4.0);
                                ui.label(RichText::new((i + 1).to_string()).color(colors::faint()));
                            });
                        });
                        for (n, c) in cols.iter().enumerate() {
                            let here = app.cursor == (i, n);
                            let blue = (selected && app.row_mode) || (here && !app.row_mode);
                            let edited = editing.as_mut().filter(|e| e.0 == i && e.1 == n);
                            let (_, r) = line.col(|ui| {
                                fill(ui, if blue { ui.visuals().selection.bg_fill } else { back });
                                if let Some((_, _, text)) = edited {
                                    cell_editor(ui, text, focus, &mut acts);
                                } else {
                                    cell(ui, app, row, c, blue, i, &mut acts);
                                }
                                if here && app.row_mode && !busy {
                                    let line = egui::Stroke::new(1.0, colors::cursor());
                                    ui.painter().rect_stroke(ui.max_rect(), 0.0, line, egui::StrokeKind::Inside);
                                }
                            });
                            if busy {
                                continue;
                            }
                            if r.double_clicked() {
                                acts.push(Act::Edit(i, n));
                            } else if r.clicked() {
                                acts.push(Act::Click(i, n));
                            } else if r.secondary_clicked() {
                                acts.push(Act::Focus(i, n));
                            }
                            r.context_menu(|ui| context(ui, i, n, c, &mut acts));
                        }
                    });
                });
        });
        self.editing = editing;
        let ctx = ui.ctx().clone();
        for a in acts {
            self.act(&ctx, a);
        }
    }

    fn act(&mut self, ctx: &egui::Context, a: Act) {
        match a {
            Act::Click(r, c) => {
                self.finish_edit();
                let m = ctx.input(|i| i.modifiers);
                if m.shift {
                    self.selected = (r.min(self.anchor)..=r.max(self.anchor)).collect();
                } else if m.command {
                    if !self.selected.remove(&r) {
                        self.selected.insert(r);
                    }
                    self.anchor = r;
                } else {
                    self.selected = BTreeSet::from([r]);
                    self.anchor = r;
                }
                self.cursor = (r, c);
            }
            Act::Focus(r, c) => {
                self.finish_edit();
                if !self.selected.contains(&r) {
                    self.selected = BTreeSet::from([r]);
                    self.anchor = r;
                }
                self.cursor = (r, c);
            }
            Act::Edit(r, c) => self.begin_edit(r, c),
            Act::Skip(r) => {
                self.rows[r].skip = !self.rows[r].skip;
                self.number_rows();
            }
            Act::Sort(c) => self.sort_by(c),
            Act::SkipAll(how) => self.skip_all(how),
            Act::Editor(r) => self.open_editor(r, 0),
            Act::LookUp(r) => self.look_up(ctx, r),
            Act::Check => self.open_check(&self.chosen()),
            Act::Properties(r) => self.dialog = Some(Dialog::Properties(r)),
            Act::Open(r, folder) => {
                let p = self.rows[r].data.path.clone();
                let p = if folder { p.parent().map(|p| p.to_path_buf()).unwrap_or(p) } else { p };
                open_external(self, &p);
            }
            Act::Case(c) => self.change_case(c),
            Act::Fill => self.fill_selection(),
            Act::Revert => {
                for i in self.chosen() {
                    let (skip, check, extras) = (self.rows[i].skip, self.rows[i].check.take(), std::mem::take(&mut self.rows[i].extras));
                    self.rows[i] = Row::new(self.rows[i].data.clone());
                    (self.rows[i].skip, self.rows[i].check, self.rows[i].extras) = (skip, check, extras);
                }
                self.number_rows();
            }
            Act::Remove => self.remove_rows(),
            Act::Trash => {
                let text = format!("{} {}", self.chosen().len(), tr("Dateien in den Papierkorb legen?", "files: move to the trash?"));
                self.dialog = Some(Dialog::Confirm { text, yes: Confirmed::TrashRows });
            }
            Act::KeepEdit(next) => {
                let at = self.editing.as_ref().map(|e| (e.0, e.1));
                self.finish_edit();
                if let (Some((r, c)), true) = (at, next) {
                    let r = (r + 1).min(self.rows.len() - 1);
                    self.cursor = (r, c);
                    self.selected = BTreeSet::from([r]);
                    self.anchor = r;
                    self.scroll_to = Some(r);
                }
            }
            Act::DropEdit => self.editing = None,
        }
    }
}

/// Colours a cell and leaves a hairline to the next one.
pub fn fill(ui: &Ui, color: Color32) {
    let mut r = ui.max_rect();
    r.max -= egui::vec2(1.0, 1.0);
    ui.painter().rect_filled(r, 0.0, color);
}

pub fn header(ui: &mut Ui, text: &str) {
    fill(ui, colors::header());
    ui.add_space(4.0);
    ui.add(Label::new(RichText::new(text).size(12.5)).truncate().selectable(false).sense(Sense::hover()));
}

fn cell_editor(ui: &mut Ui, text: &mut String, focus: bool, acts: &mut Vec<Act>) {
    let r = ui.add_sized(ui.available_size(), egui::TextEdit::singleline(text).margin(egui::Margin::symmetric(3, 0)));
    if focus {
        r.request_focus();
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        acts.push(Act::DropEdit);
    } else if r.lost_focus() {
        acts.push(Act::KeepEdit(ui.input(|i| i.key_pressed(Key::Enter))));
    }
}

/// A checkbox drawn by hand, so that a table row stays low.
pub fn check_mark(ui: &mut Ui, on: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(ui.available_size(), Sense::click());
    let square = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(12.0));
    ui.painter().rect(square, 1.0, colors::list(), egui::Stroke::new(1.0, colors::outline()), egui::StrokeKind::Inside);
    if on {
        let p = |x: f32, y: f32| square.min + egui::vec2(x, y);
        ui.painter().line(vec![p(2.5, 6.0), p(5.0, 9.0), p(9.5, 3.0)], egui::Stroke::new(2.0, colors::good()));
    }
    r.clicked()
}

fn cell(ui: &mut Ui, app: &App, row: &Row, c: &Column, blue: bool, i: usize, acts: &mut Vec<Act>) {
    match c {
        Column::Skip => {
            if check_mark(ui, row.skip) && !app.busy() {
                acts.push(Act::Skip(i));
            }
            return;
        }
        Column::Vbr => {
            check_mark(ui, row.data.audio.vbr);
            return;
        }
        _ => {}
    }
    let text = app.cell_text(row, c);
    if text.is_empty() {
        return;
    }
    let changed = match c {
        Column::Field(f) => row.values[*f] != row.data.values[*f],
        Column::NewName => row.name.is_some(),
        Column::Pictures => row.pics.is_some(),
        _ => false,
    };
    let color = if blue {
        Color32::WHITE
    } else if row.skip {
        colors::faint()
    } else if changed {
        colors::changed()
    } else {
        match (c, &row.result) {
            (Column::Result, Some(Err(_))) => colors::bad(),
            (Column::Result, Some(Ok(_))) => colors::good(),
            (Column::Check, _) => row.verdict().map_or(colors::text(), super::check::state_color),
            _ => colors::text(),
        }
    };
    let mut rich = RichText::new(text.replace(['\n', '\r'], " ")).color(color).size(12.5);
    if changed {
        rich = rich.strong();
    }
    let label = Label::new(rich).truncate().selectable(false).sense(Sense::hover());
    let right = matches!(c, Column::Bitrate | Column::Samplerate | Column::Duration | Column::Size | Column::TagSize | Column::Pictures);
    if right {
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(4.0);
            ui.add(label);
        });
    } else {
        ui.add_space(4.0);
        ui.add(label);
    }
}

fn context(ui: &mut Ui, i: usize, n: usize, c: &Column, acts: &mut Vec<Act>) {
    let mut item = |ui: &mut Ui, text: &str, a: Act| {
        if ui.button(text).clicked() {
            acts.push(a);
            ui.close();
        }
    };
    item(ui, tr("▶ Abspielen  (Strg+O)", "▶ Play  (Ctrl+O)"), Act::Open(i, false));
    item(ui, tr("Ordner zeigen", "Open folder"), Act::Open(i, true));
    ui.separator();
    item(ui, tr("Alle Tags bearbeiten …  (Strg+G)", "Full tag edit …  (Ctrl+G)"), Act::Editor(i));
    item(ui, tr("Zum Lied nachschlagen …  (Strg+L)", "Look up the song …  (Ctrl+L)"), Act::LookUp(i));
    item(ui, tr("Angaben suchen und prüfen …", "Find and check details …"), Act::Check);
    item(ui, tr("Eigenschaften …  (Strg+P)", "Properties …  (Ctrl+P)"), Act::Properties(i));
    if matches!(c, Column::Field(_) | Column::Name | Column::NewName) {
        item(ui, tr("Zelle bearbeiten  (F2)", "Edit cell  (F2)"), Act::Edit(i, n));
    }
    if matches!(c, Column::Field(_)) {
        item(ui, tr("Wert in alle markierten Zeilen", "Copy value to all selected rows"), Act::Fill);
        ui.menu_button(tr("Schreibweise", "Case"), |ui| {
            for case in Case::ALL {
                item(ui, case.name(), Act::Case(case));
            }
        });
    }
    item(ui, tr("Änderungen verwerfen", "Discard changes"), Act::Revert);
    ui.separator();
    ui.menu_button(tr("Übergehen", "Skip"), |ui| {
        item(ui, tr("Alle  (Strg+H)", "All  (Ctrl+H)"), Act::SkipAll(0));
        item(ui, tr("Keine  (Strg+N)", "None  (Ctrl+N)"), Act::SkipAll(1));
        item(ui, tr("Umkehren  (Strg+I)", "Invert  (Ctrl+I)"), Act::SkipAll(2));
    });
    item(ui, tr("Aus der Liste nehmen  (Strg+Entf)", "Remove from list  (Ctrl+Del)"), Act::Remove);
    item(ui, tr("Datei in den Papierkorb …", "Move file to trash …"), Act::Trash);
}
