//! Window with the verdicts on artist, title and year, and the proposals to take over.

use std::collections::HashMap;
use std::path::PathBuf;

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
    Edit(usize, usize),
    /// The typing is over; `false` drops the text.
    Typed(usize, bool),
    LookUp(usize),
    Browse(String),
}

/// The present value and below it the proposal, which can be clicked.
fn value(ui: &mut Ui, now: &str, proposal: Option<&str>, free: bool) -> bool {
    let mut clicked = false;
    ui.vertical(|ui| {
        ui.add_space(2.0);
        let t = if now.is_empty() { RichText::new(tr("fehlt", "missing")).color(colors::bad()) } else { RichText::new(now) };
        ui.add(egui::Label::new(t).truncate().selectable(false).sense(egui::Sense::hover())).on_hover_text(format!("{now}\n{}", tr("Doppelklick: ändern", "Double click: edit")));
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
        self.dialog = Some(Dialog::Check(CheckView { paths, ..Default::default() }));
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

        if v.only_open {
            list.retain(|i| states[i] != Some(State::Fits));
        }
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
        let mut connect = false;
        ui.horizontal(|ui| {
            let hint = tr(
                "Claude darf dann diese Lieder ansehen und Angaben und Wissenswertes vorschlagen: Dateiname, Künstler, Titel, Jahr, Album, Ergebnis der Prüfung und deine Infos. Die Musik selbst bekommt Claude nicht. Was du davon übernimmst, entscheidest du.",
                "Claude may then see these songs and propose details and facts: filename, artist, title, year, album, verdict and your facts. Claude does not get the music. You decide what to take over.",
            );
            let button = egui::Button::new(format!("💬 {} ({})", tr("Für Claude freigeben", "Hand to Claude"), list.len()));
            if ui.add_enabled(free && !list.is_empty(), button).on_hover_text(hint).clicked() {
                self.share_songs(&list);
            }
            connect = ui.button(tr("Verbinden …", "Connect …")).on_hover_text(tr("So findet Claude diese Lieder", "How Claude finds these songs")).clicked();
            let n = self.share.active();
            if n > 0 {
                ui.label(format!("{n} {}", tr("Lieder freigegeben", "songs handed over")));
                let hint = tr("Claude sieht die Lieder dann nicht mehr. Offene Vorschläge bleiben.", "Claude no longer sees the songs. Open proposals stay.");
                if ui.button(tr("Freigabe beenden", "Stop sharing")).on_hover_text(hint).clicked() {
                    self.stop_sharing();
                }
            }
            let n = self.share.waiting_facts();
            if n > 0 {
                let t = tr("Neue Infos: # (💡 neben dem Lied)", "New facts: # (💡 next to the song)").replace('#', &n.to_string());
                ui.label(RichText::new(t).color(colors::changed()));
            }
        });
        egui::Panel::bottom("check buttons").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let t = format!("{} ({})", tr("Alle Vorschläge übernehmen", "Take over all proposals"), proposed.len());
                if ui.add_enabled(free && !proposed.is_empty(), egui::Button::new(t)).clicked() {
                    for &i in &proposed {
                        (0..3).for_each(|f| self.rows[i].take_proposal(f));
                        self.decided(i);
                    }
                }
                if ui.button(tr("Schließen", "Close")).clicked() {
                    stay = false;
                }
                let t = tr(
                    "Doppelklick auf Künstler, Titel oder Jahr ändert den Wert. In die Dateien kommt alles erst mit „Aktualisieren“ (F8). Ein anderes Jahr wird als Originaljahr eingetragen, das Jahr des Albums bleibt.",
                    "Double click artist, title or year to edit. \"Update\" (F8) writes to the files. Another year is entered as original year, the year of the album stays.",
                );
                ui.add(egui::Label::new(RichText::new(t).size(11.5).weak()).wrap());
            });
        });
        let mut act = None;
        let facts = |r: &Row| self.share.facts(&r.data.path).len();
        check_table(ui, &self.rows, &list, free, &facts, &mut v.editing, &mut act);
        match act {
            Some(Act::Take(i, f)) => {
                self.rows[i].take_proposal(f);
                self.decided(i);
            }
            Some(Act::Edit(i, f)) => v.editing = Some((self.rows[i].data.path.clone(), f, self.rows[i].check_values()[f].clone())),
            Some(Act::Typed(i, keep)) => {
                if let Some((_, f, text)) = v.editing.take().filter(|_| keep) {
                    if !self.rows[i].type_value(f, &text) {
                        self.status = tr("Das Jahr braucht vier Ziffern.", "The year needs four digits.").into();
                    }
                }
            }
            Some(Act::Keep(i)) => {
                self.rows[i].declare_right();
                self.decided(i);
            }
            Some(Act::Browse(url)) => self.browse(&url),
            Some(Act::LookUp(i)) => {
                self.look_up(&ctx, i);
                if let Some(Dialog::Lookup(l)) = &mut self.dialog {
                    l.back = Some(std::mem::take(v));
                }
            }
            None => {}
        }
        if connect {
            self.dialog = Some(Dialog::Claude(Some(std::mem::take(v))));
        }
        stay
    }
}

/// The program as a command, also after an update has replaced the running file.
fn own_command() -> String {
    let p = std::env::current_exe().map_or("consigliere".into(), |p| p.to_string_lossy().into_owned());
    p.strip_suffix(" (deleted)").unwrap_or(&p).to_string()
}

/// How to connect Claude to this program.
pub fn connect(ui: &mut Ui) -> bool {
    let mut stay = true;
    let program = own_command();
    let quoted = if program.contains(' ') { format!("\"{program}\"") } else { program.clone() };
    let part = |ui: &mut Ui, head: &str, text: &str, code: &str| {
        super::caption(ui, head);
        ui.add(egui::Label::new(text).wrap());
        egui::Frame::new().fill(colors::label()).inner_margin(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(code).monospace().size(12.0)).wrap().selectable(true));
        });
        if ui.button(tr("Kopieren", "Copy")).clicked() {
            ui.ctx().copy_text(code.to_string());
        }
        ui.add_space(8.0);
    };
    egui::Panel::bottom("connect buttons").show(ui, |ui| {
        ui.add_space(4.0);
        stay = !ui.button(tr("Schließen", "Close")).clicked();
    });
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let t = tr(
            "Einmal einrichten, dann kann Claude die Lieder sehen, die du unter „Angaben prüfen“ freigibst, und Vorschläge machen. Nötig ist Claude Code oder die Claude-App auf diesem Rechner; die Angaben zu den Liedern gehen dabei an Anthropic.",
            "Set it up once, then Claude can see the songs you hand over under \"Check details\" and make proposals. It needs Claude Code or the Claude app on this computer; the details of the songs are sent to Anthropic.",
        );
        ui.add(egui::Label::new(t).wrap());
        ui.add_space(8.0);
        part(ui, "1a. Claude Code", tr("Diesen Befehl einmal im Terminal ausführen:", "Run this command once in a terminal:"), &format!("claude mcp add --scope user consigliere -- {quoted} --mcp"));
        let json = serde_json::json!({"mcpServers": {"consigliere": {"command": program, "args": ["--mcp"]}}});
        let t = tr("Oder in der Claude-App unter Einstellungen → Entwickler → Konfiguration bearbeiten eintragen und die App neu starten:", "Or enter this in the Claude app under Settings → Developer → Edit config, and restart the app:");
        part(ui, tr("1b. Claude-App", "1b. Claude app"), t, &format!("{json:#}"));
        let ask = tr(
            "Sieh dir die Lieder an, die ich in Consigliere freigegeben habe. Prüfe Künstler, Titel und Jahr der unklaren und schlage zu jedem Lied ein bis zwei interessante Infos vor.",
            "Look at the songs I have handed over in Consigliere. Check artist, title and year of the unclear ones and propose one or two interesting facts for every song.",
        );
        part(ui, tr("2. Claude bitten", "2. Ask Claude"), tr("Lieder freigeben, dann zum Beispiel:", "Hand over songs, then for example:"), ask);
    });
    stay
}

fn check_table(ui: &mut Ui, rows: &[Row], list: &[usize], free: bool, facts: &dyn Fn(&Row) -> usize, editing: &mut Option<(PathBuf, usize, String)>, act: &mut Option<Act>) {
    TableBuilder::new(ui)
        .id_salt("checks")
        .striped(true)
        .auto_shrink(false)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Width::exact(96.0))
        .column(Width::initial(180.0).at_least(160.0).clip(true).resizable(true))
        .column(Width::initial(220.0).at_least(200.0).clip(true).resizable(true))
        .column(Width::exact(62.0))
        .column(Width::remainder().at_least(80.0).clip(true))
        .column(Width::exact(136.0))
        .header(20.0, |mut h| {
            for t in [tr("Ergebnis", "Verdict"), tr("Künstler", "Artist"), tr("Titel", "Title"), tr("Jahr", "Year"), tr("Quelle", "Source"), ""] {
                h.col(|ui| {
                    ui.strong(t);
                });
            }
        })
        .body(|body| {
            body.rows(50.0, list.len(), |mut line| {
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
                    let typed = editing.as_mut().filter(|e| e.0 == row.data.path && e.1 == f && free);
                    let here = typed.is_some();
                    let (_, cell) = line.col(|ui| match typed {
                        Some((_, _, text)) => {
                            let id = egui::Id::unique(("check edit", &row.data.path, f));
                            let new = ui.memory(|m| !m.has_focus(id)) && ui.ctx().read_response(id).is_none();
                            let r = ui.add(egui::TextEdit::singleline(text).id(id).desired_width(ui.available_width() - 8.0));
                            if new {
                                r.request_focus();
                            } else if r.lost_focus() {
                                *act = Some(Act::Typed(i, !ui.input(|i| i.key_pressed(egui::Key::Escape))));
                            }
                        }
                        None => {
                            if value(ui, now, proposals[f].as_deref(), free) {
                                *act = Some(Act::Take(i, f));
                            }
                        }
                    });
                    if cell.double_clicked() && free && !here {
                        *act = Some(Act::Edit(i, f));
                    }
                }
                line.col(|ui| {
                    ui.vertical(|ui| {
                        ui.add_space(2.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        match row.check.as_ref().map(|c| &c.answer) {
                            Some(Ok(f)) if state != Some(State::Changed) => {
                                for (text, url) in &f.sources {
                                    if url.is_empty() {
                                        ui.add(egui::Label::new(RichText::new(text).size(12.0)).truncate()).on_hover_text(text);
                                        continue;
                                    }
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
                        let (name, hint) = match facts(row) {
                            0 => ("🔎".to_string(), tr("Zum Lied nachschlagen", "Look up the song")),
                            n => (format!("💡 {n}"), tr("Infos ansehen, die Claude vorschlägt", "See the facts Claude proposes")),
                        };
                        if ui.button(name).on_hover_text(hint).clicked() {
                            *act = Some(Act::LookUp(i));
                        }
                        let hint = tr("Die jetzigen Angaben stimmen, Vorschläge verwerfen", "The present values are right, drop the proposals");
                        if matches!(state, Some(State::Doubt | State::Unknown | State::Changed)) && ui.button(tr("Stimmt so", "It's right")).on_hover_text(hint).clicked() {
                            *act = Some(Act::Keep(i));
                        }
                    });
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields;
    use eframe::App as _;
    use egui::{Event, Key, PointerButton, Pos2};

    /// Draws one frame and returns where a text is on the screen.
    fn frame(ctx: &egui::Context, a: &mut App, time: &mut f64, events: Vec<Event>, text: &str) -> Option<Pos2> {
        fn find(s: &egui::Shape, text: &str) -> Option<Pos2> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos + t.galley.size() * 0.5),
                egui::Shape::Vec(v) => v.iter().rev().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        *time += 0.05;
        let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1300.0, 850.0));
        let mut f = eframe::Frame::_new_kittest();
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(*time), events, ..Default::default() }, |ui| {
            a.logic(&ui.ctx().clone(), &mut f);
            a.ui(ui, &mut f);
        });
        out.textures_delta.clear();
        out.shapes.iter().rev().find_map(|s| find(&s.shape, text))
    }

    fn key(key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
    }

    #[test]
    fn a_double_click_edits_a_value() {
        let (dir, _) = crate::tags::tests::samples("typed");
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        (a.rows[1].values[fields::ARTIST], a.rows[1].values[fields::TITLE]) = ("Band".into(), "Altes Lied".into());
        // Only the window shows it.
        a.page = crate::app::Page::Restructure;
        a.open_check(&[0, 1]);
        let mut time = 1.0;
        let mut edit = |a: &mut App, last: Key| {
            let pos = (0..4).filter_map(|_| frame(&ctx, a, &mut time, Vec::new(), "Altes Lied")).last().expect("the title is shown");
            let click = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(pos)], vec![click(true)], vec![click(false)], vec![click(true)], vec![click(false)], vec![], vec![Event::Text(" neu".into())], vec![key(last)], vec![], vec![]] {
                frame(&ctx, a, &mut time, events, "");
            }
            assert!(matches!(&a.dialog, Some(Dialog::Check(v)) if v.editing.is_none()));
        };
        edit(&mut a, Key::Escape);
        assert_eq!(a.rows[1].values[fields::TITLE], "Altes Lied");
        edit(&mut a, Key::Enter);
        assert_eq!(a.rows[1].values[fields::TITLE], "Altes Lied neu");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
