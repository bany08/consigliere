//! Window with the verdicts on artist, title and year, and the proposals to take over.

use std::collections::HashMap;

use eframe::egui::{self, Color32, RichText, Ui};
use egui_extras::{Column as Width, TableBuilder};

use super::colors;
use crate::app::{App, CheckView, Dialog, Row};
use crate::check::State;
use crate::i18n::tr;

pub fn state_color(s: State) -> Color32 {
    match s {
        State::Fits => colors::good(),
        State::Doubt => colors::bad(),
        _ => colors::text(),
    }
}

enum Act {
    Take(usize, usize),
    Keep(usize),
    LookUp(usize),
    Browse(String),
}

/// The present value and below it the proposal, which can be clicked.
fn value(ui: &mut Ui, now: &str, proposal: Option<&str>, free: bool) -> bool {
    let mut clicked = false;
    ui.vertical(|ui| {
        ui.add_space(2.0);
        let t = if now.is_empty() { RichText::new(tr("fehlt", "missing")).color(colors::bad()) } else { RichText::new(now) };
        ui.add(egui::Label::new(t).truncate()).on_hover_text(now);
        if let Some(p) = proposal {
            let button = egui::Button::new(RichText::new(format!("→ {p}")).strong()).small().truncate();
            clicked = ui.add_enabled(free, button).on_hover_text(format!("{}: {p}", tr("Übernehmen", "Take over"))).clicked();
        }
    });
    clicked
}

impl App {
    pub fn open_check(&mut self, rows: &[usize]) {
        self.finish_edit();
        let paths = rows.iter().map(|&i| self.rows[i].data.path.clone()).collect();
        self.dialog = Some(Dialog::Check(CheckView { paths, only_open: false }));
    }

    pub(super) fn check_view(&mut self, ui: &mut Ui, v: &mut CheckView) -> bool {
        let ctx = ui.ctx().clone();
        let mut stay = true;
        let free = !self.busy();
        let places: HashMap<_, _> = self.rows.iter().enumerate().map(|(i, r)| (&r.data.path, i)).collect();
        let mut list: Vec<usize> = v.paths.iter().filter_map(|p| places.get(p).copied()).collect();
        let states: HashMap<usize, Option<State>> = list.iter().map(|&i| (i, self.rows[i].check_state())).collect();
        let count = |s: State| states.values().filter(|x| **x == Some(s)).count();
        let total = list.len();
        let proposed: Vec<usize> = list.iter().copied().filter(|i| states[i] == Some(State::Doubt)).collect();

        let hint = tr(
            "Vergleicht Künstler, Titel und das Jahr der ersten Veröffentlichung mit MusicBrainz, bei Zweifeln auch mit Wikipedia. Gesendet werden nur Künstler und Titel. Je Lied dauert es einige Sekunden, bei überlastetem Dienst auch eine halbe Minute.",
            "Compares artist, title and the year of the first release with MusicBrainz, and with Wikipedia in case of doubt. Only artist and title are sent. Each song takes a few seconds, up to half a minute if the service is busy.",
        );
        ui.add(egui::Label::new(RichText::new(hint).weak()).wrap());
        ui.horizontal(|ui| {
            let open = states.values().filter(|s| s.is_none_or(State::open)).count();
            let (name, n) = if open == 0 { (tr("Alle noch einmal prüfen", "Check all again"), total) } else { (tr("Prüfen", "Check"), open) };
            if ui.add_enabled(free && total > 0, egui::Button::new(format!("▶ {name} ({n})"))).clicked() {
                self.check_songs(&ctx, &v.paths);
            }
            if let Some(j) = &self.job {
                let part = if j.total > 0 { j.done as f32 / j.total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(part).desired_width(150.0).text(format!("{} / {}", j.done, j.total)));
                if ui.button(tr("Abbrechen", "Cancel")).clicked() {
                    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            ui.checkbox(&mut v.only_open, tr("Passende ausblenden", "Hide those that fit"));
            for s in [State::Fits, State::Doubt, State::Unknown, State::Failed, State::Changed, State::Incomplete] {
                let n = count(s);
                if n > 0 {
                    ui.label(RichText::new(format!("{n} {}", s.name())).color(state_color(s)));
                }
            }
        });
        egui::Panel::bottom("check buttons").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let t = format!("{} ({})", tr("Alle Vorschläge übernehmen", "Take over all proposals"), proposed.len());
                if ui.add_enabled(free && !proposed.is_empty(), egui::Button::new(t)).clicked() {
                    for &i in &proposed {
                        (0..3).for_each(|f| self.rows[i].take_proposal(f));
                    }
                }
                if ui.button(tr("Schließen", "Close")).clicked() {
                    stay = false;
                }
                let t = tr(
                    "In die Dateien kommt alles erst mit „Aktualisieren“ (F8). Ein anderes Jahr wird als Originaljahr eingetragen, das Jahr des Albums bleibt.",
                    "\"Update\" (F8) writes to the files. Another year is entered as original year, the year of the album stays.",
                );
                ui.add(egui::Label::new(RichText::new(t).size(11.5).weak()).wrap());
            });
        });
        if v.only_open {
            list.retain(|i| states[i] != Some(State::Fits));
        }
        let mut act = None;
        check_table(ui, &self.rows, &list, free, &mut act);
        match act {
            Some(Act::Take(i, f)) => self.rows[i].take_proposal(f),
            Some(Act::Keep(i)) => self.rows[i].declare_right(),
            Some(Act::Browse(url)) => self.browse(&url),
            Some(Act::LookUp(i)) => {
                self.look_up(&ctx, i);
                if let Some(Dialog::Lookup(l)) = &mut self.dialog {
                    l.back = Some(CheckView { paths: std::mem::take(&mut v.paths), only_open: v.only_open });
                }
            }
            None => {}
        }
        stay
    }
}

fn check_table(ui: &mut Ui, rows: &[Row], list: &[usize], free: bool, act: &mut Option<Act>) {
    TableBuilder::new(ui)
        .id_salt("checks")
        .striped(true)
        .auto_shrink(false)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Width::exact(96.0))
        .column(Width::initial(180.0).at_least(160.0).clip(true).resizable(true))
        .column(Width::initial(220.0).at_least(200.0).clip(true).resizable(true))
        .column(Width::exact(62.0))
        .column(Width::remainder().at_least(80.0).clip(true))
        .column(Width::exact(104.0))
        .header(20.0, |mut h| {
            for t in [tr("Ergebnis", "Verdict"), tr("Künstler", "Artist"), tr("Titel", "Title"), tr("Jahr", "Year"), tr("Quelle", "Source"), ""] {
                h.col(|ui| {
                    ui.strong(t);
                });
            }
        })
        .body(|body| {
            body.rows(44.0, list.len(), |mut line| {
                let i = list[line.index()];
                let row = &rows[i];
                let state = row.check_state();
                line.col(|ui| {
                    let t = state.map_or(RichText::new(tr("offen", "open")).color(colors::faint()), |s| RichText::new(s.name()).color(state_color(s)));
                    let file = row.data.path.file_name().unwrap_or_default().to_string_lossy();
                    ui.label(t).on_hover_text(file);
                });
                let proposals = row.proposals();
                for (f, now) in row.check_values().iter().enumerate() {
                    line.col(|ui| {
                        if value(ui, now, proposals[f].as_deref(), free) {
                            *act = Some(Act::Take(i, f));
                        }
                    });
                }
                line.col(|ui| {
                    ui.vertical(|ui| {
                        ui.add_space(2.0);
                        match row.check.as_ref().map(|c| &c.answer) {
                            Some(Ok(f)) if state != Some(State::Changed) => {
                                for (text, url) in &f.sources {
                                    let link = egui::Label::new(RichText::new(text).color(colors::link()).size(12.0)).truncate().sense(egui::Sense::click());
                                    if ui.add(link).on_hover_text(text).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        *act = Some(Act::Browse(url.clone()));
                                    }
                                }
                            }
                            Some(Err(e)) if state == Some(State::Failed) => {
                                ui.add(egui::Label::new(RichText::new(e).size(12.0)).truncate()).on_hover_text(e);
                            }
                            _ => {}
                        }
                    });
                });
                line.col(|ui| {
                    ui.add_enabled_ui(free, |ui| {
                        if ui.button("🔎").on_hover_text(tr("Zum Lied nachschlagen", "Look up the song")).clicked() {
                            *act = Some(Act::LookUp(i));
                        }
                        let hint = tr("Die jetzigen Angaben stimmen, Vorschläge verwerfen", "The present values are right, drop the proposals");
                        if matches!(state, Some(State::Doubt | State::Unknown)) && ui.button(tr("Stimmt so", "It's right")).on_hover_text(hint).clicked() {
                            *act = Some(Act::Keep(i));
                        }
                    });
                });
            });
        });
}
