//! Window to find and check details of songs, and to take over the proposals.

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, Ui};
use egui_extras::{Column as Width, TableBuilder};

use super::colors;
use crate::app::{App, CheckView, Dialog, Row};
use crate::check::State;
use crate::i18n::tr;
use crate::offers::{self, Offer};

pub fn state_color(s: State) -> Color32 {
    match s {
        State::Fits => colors::good(),
        State::Doubt => colors::bad(),
        State::Offer => colors::changed(),
        _ => colors::text(),
    }
}

enum Act {
    /// Song, value and which of its proposals.
    Take(usize, usize, usize),
    Keep(usize),
    /// Loads the proposed cover.
    Show(usize),
    Edit(usize, usize),
    /// The typing is over; `false` drops the text.
    Typed(usize, bool),
    /// Empties the album.
    NoAlbum(usize),
    LookUp(usize),
    Browse(String),
}

enum Click {
    Take(usize),
    Empty,
}

/// The present value and below it the proposals. `x` adds a button that empties the value.
fn value(ui: &mut Ui, now: &str, needed: bool, proposals: &[String], hint: &str, free: bool, x: bool) -> Option<Click> {
    let mut clicked = None;
    ui.vertical(|ui| {
        ui.add_space(2.0);
        let t = match now {
            "" if needed => RichText::new(tr("fehlt", "missing")).color(colors::bad()),
            "" => RichText::new("–").color(colors::faint()),
            _ => RichText::new(now),
        };
        let label = egui::Label::new(t).truncate().selectable(false).sense(egui::Sense::hover());
        let text = format!("{now}\n{hint}");
        if x && !now.is_empty() {
            // In line with the values next to it.
            ui.spacing_mut().interact_size.y = 0.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let room = (ui.available_width() - 26.0).max(10.0);
                ui.scope(|ui| {
                    ui.set_max_width(room);
                    ui.add(label).on_hover_text(text.trim());
                });
                let hint = tr("Album leeren, etwa bei einer reinen Single. Jahr und Tracknummer bleiben.", "Empty the album, such as for a song that was only a single. Year and track number stay.");
                if ui.add_enabled(free, egui::Button::new("✖").small()).on_hover_text(hint).clicked() {
                    clicked = Some(Click::Empty);
                }
            });
        } else {
            ui.add(label).on_hover_text(text.trim());
        }
        for (n, p) in proposals.iter().take(MOST).enumerate() {
            let button = egui::Button::new(RichText::new(format!("→ {p}")).strong()).small().truncate();
            if ui.add_enabled(free, button).on_hover_text(format!("{}: {p}", tr("Übernehmen", "Take over"))).clicked() {
                clicked = Some(Click::Take(n));
            }
        }
    });
    clicked
}

/// Genre, film and album have this place among the values of a row.
const EXTRA: usize = 3;
/// Proposals shown for one value, and covers.
const MOST: usize = 4;
const MOST_COVERS: usize = 3;

/// All proposals and sources must fit in.
fn height(row: &Row) -> f32 {
    let sources = row.check.as_ref().and_then(|c| c.answer.as_ref().ok()).map_or(0, |f| f.sources.len()) + row.extra_sources().len();
    let texts = row.proposals().iter().map(Vec::len).chain((0..offers::COVER).map(|w| row.offers(w).len())).max().unwrap_or(0).min(MOST);
    let covers = row.offers(offers::COVER).len().min(MOST_COVERS);
    (28.0 + 22.0 * texts as f32).max(4.0 + 48.0 * covers as f32).max(6.0 + 14.5 * sources.min(8) as f32).max(50.0)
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
        let states: HashMap<usize, Option<State>> = list.iter().map(|&i| (i, self.rows[i].verdict())).collect();
        let count = |s: State| states.values().filter(|x| **x == Some(s)).count();
        // Covers that nobody has seen yet are not taken over with the others.
        let ready = |r: &Row| r.check_state() == Some(State::Doubt) || (0..offers::COVER).any(|w| !r.offers(w).is_empty()) || r.seen_cover().is_some();
        let proposed: Vec<usize> = list.iter().copied().filter(|&i| ready(&self.rows[i])).collect();
        let unseen: Vec<usize> = list.iter().copied().filter(|&i| self.rows[i].unseen_covers().next().is_some()).collect();
        let (open, all) = (self.to_check(&list, false), self.to_check(&list, true));

        if v.only_open {
            list.retain(|i| states[i] != Some(State::Fits));
        }
        let hint = tr(
            "Es wird nichts überschrieben: Alles Gefundene steht als Vorschlag unter dem jetzigen Wert. Künstler, Titel und das Jahr der ersten Veröffentlichung werden mit MusicBrainz verglichen, bei Zweifeln auch mit Wikipedia. Genre und Film/Serie werden nur gesucht, wo sie fehlen. Gesendet werden nur Künstler und Titel.",
            "Nothing is overwritten: everything found is shown as a proposal below the present value. Artist, title and the year of the first release are compared with MusicBrainz, and with Wikipedia in case of doubt. Genre and film/series are looked up only where they are missing. Only artist and title are sent.",
        );
        ui.add(egui::Label::new(RichText::new(hint).weak()).wrap());
        ui.horizontal(|ui| {
            ui.add_enabled_ui(free, |ui| {
                ui.label(tr("Suchen nach:", "Look for:"));
                let p = &mut self.s.look_for;
                ui.checkbox(&mut p.names, tr("Künstler, Titel und Jahr", "Artist, title and year"));
                ui.checkbox(&mut p.genre, "Genre").on_hover_text(tr("Die Musikrichtung des Künstlers, nur wo das Feld leer ist", "The style of the artist, only where the field is empty"));
                let hint = tr("Am Albumnamen oder an einem Soundtrack der ersten beiden Jahre erkannt, nur wo das Feld leer ist", "Recognised by the album or by a soundtrack of the first two years, only where the field is empty");
                ui.checkbox(&mut p.film, tr("Film/Serie", "Film/series")).on_hover_text(hint);
            });
            let (name, n) = if open == 0 { (tr("Noch einmal suchen", "Search again"), all) } else { (tr("Suchen und prüfen", "Find and check"), open) };
            if ui.add_enabled(free && n > 0, egui::Button::new(format!("▶ {name} ({n})"))).clicked() {
                self.check_songs(&ctx, &v.paths);
            }
            if let Some(j) = &self.job {
                let part = if j.total > 0 { j.done as f32 / j.total as f32 } else { 0.0 };
                ui.add(egui::ProgressBar::new(part).desired_width(150.0).text(format!("{} / {}", j.done, j.total)));
                if ui.button(tr("Abbrechen", "Cancel")).clicked() {
                    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut v.only_open, tr("Passende ausblenden", "Hide those that fit"));
            for s in [State::Fits, State::Offer, State::Doubt, State::Unknown, State::Failed, State::Changed, State::Incomplete] {
                let n = count(s);
                if n > 0 {
                    ui.label(RichText::new(format!("{n} {}", s.name())).color(state_color(s)));
                }
            }
        });
        let mut connect = false;
        ui.horizontal(|ui| {
            let hint = tr(
                "Claude darf dann diese Lieder ansehen und Angaben, Titelbilder und Wissenswertes vorschlagen: Dateiname, Künstler, Titel, Jahr, Album, Genre, Film/Serie, ob ein Titelbild da ist, Ergebnis der Prüfung und deine Infos. Die Musik selbst bekommt Claude nicht. Was du davon übernimmst, entscheidest du.",
                "Claude may then see these songs and propose details, covers and facts: filename, artist, title, year, album, genre, film/series, whether there is a cover, verdict and your facts. Claude does not get the music. You decide what to take over.",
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
            if !unseen.is_empty() {
                let hint = tr("Lädt die Bilder, die Claude vorschlägt, zum Ansehen aus dem Internet", "Loads the pictures Claude proposes from the internet to look at");
                let t = format!("{} ({})", tr("Titelbilder ansehen", "Look at covers"), unseen.len());
                if ui.add_enabled(!self.loading_covers(), egui::Button::new(t)).on_hover_text(hint).clicked() {
                    self.load_covers(&ctx, &unseen);
                }
            }
            if self.loading_covers() {
                ui.spinner();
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
                let hint = tr("Zahl der Lieder mit Vorschlägen. Gibt es mehrere, zählt der oberste. Titelbilder nur, wenn sie schon zu sehen sind.", "Number of songs with proposals. If there are several, the first one counts. Covers only if they are shown already.");
                if ui.add_enabled(free && !proposed.is_empty(), egui::Button::new(t)).on_hover_text(hint).clicked() {
                    for &i in &proposed {
                        let r = &mut self.rows[i];
                        (0..3).for_each(|f| r.take_proposal(f, 0));
                        (0..offers::COVER).for_each(|w| r.take_offer(w, 0));
                        if let Some(n) = r.seen_cover() {
                            r.take_offer(offers::COVER, n);
                        }
                        self.decided(i);
                    }
                }
                if ui.button(tr("Schließen", "Close")).clicked() {
                    stay = false;
                }
                let t = tr(
                    "Doppelklick auf Künstler, Titel, Jahr, Genre, Film oder Album ändert oder leert den Wert. In die Dateien kommt alles erst mit „Aktualisieren“ (F8). Ein anderes Jahr wird als Originaljahr eingetragen, das Jahr des Albums bleibt.",
                    "Double click artist, title, year, genre, film or album to edit or empty it. \"Update\" (F8) writes to the files. Another year is entered as original year, the year of the album stays.",
                );
                ui.add(egui::Label::new(RichText::new(t).size(11.5).weak()).wrap());
            });
        });
        self.trail_view(ui);
        let mut covers: HashMap<String, egui::TextureHandle> = HashMap::new();
        for &i in &list {
            for o in self.rows[i].offers(offers::COVER).to_vec() {
                if let Offer::Cover { link, picture: Some(Ok(p)) } = o {
                    covers.extend(self.texture(&ctx, &format!("offer {link}"), &p.data).map(|t| (link, t)));
                }
            }
        }
        let mut act = None;
        let facts = |r: &Row| self.share.facts(&r.data.path).len();
        let look = Look { rows: &self.rows, list: &list, free, facts: &facts, covers: &covers, loading: self.loading_covers() };
        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
            ui.set_min_width(1175.0);
            check_table(ui, look, &mut v.editing, &mut act);
        });
        match act {
            Some(Act::Take(i, f, n)) => {
                if f < EXTRA { self.rows[i].take_proposal(f, n) } else { self.rows[i].take_offer(f - EXTRA, n) }
                self.decided(i);
            }
            Some(Act::Show(i)) => self.load_covers(&ctx, &[i]),
            Some(Act::Edit(i, f)) => {
                let r = &self.rows[i];
                let now = if f < EXTRA { r.check_values()[f].clone() } else { r.present(f - EXTRA).to_string() };
                v.editing = Some((r.data.path.clone(), f, now));
            }
            Some(Act::Typed(i, keep)) => {
                if let Some((_, f, text)) = v.editing.take().filter(|_| keep) {
                    if !self.rows[i].type_value(f, &text) {
                        self.status = tr("Das Jahr braucht vier Ziffern.", "The year needs four digits.").into();
                    }
                }
            }
            Some(Act::NoAlbum(i)) => {
                self.rows[i].type_value(EXTRA + offers::ALBUM, "");
                self.decided(i);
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

    /// What the search is doing and has done, so that nobody takes waiting for a crash.
    fn trail_view(&mut self, ui: &mut Ui) {
        if self.trail.is_empty() {
            return;
        }
        let mut hide = false;
        egui::Panel::bottom("check trail").resizable(true).default_size(120.0).size_range(70.0..=300.0).show(ui, |ui| {
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                match self.job.as_ref().and_then(|j| j.doing.as_ref()) {
                    Some((doing, since)) => {
                        ui.spinner();
                        ui.strong(doing);
                        ui.label(RichText::new(format!("{} {} s", tr("seit", "for"), since.elapsed().as_secs())).weak());
                        // The seconds go on while nothing else happens.
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                    }
                    None => {
                        ui.strong(tr("Verlauf der Suche", "Course of the search"));
                        hide = ui.small_button(tr("Ausblenden", "Hide")).clicked();
                    }
                }
            });
            let font = egui::TextStyle::Small.resolve(ui.style());
            let height = ui.fonts_mut(|f| f.row_height(&font));
            egui::ScrollArea::vertical().id_salt("trail").auto_shrink(false).stick_to_bottom(true).show_rows(ui, height, self.trail.len(), |ui, rows| {
                for line in &self.trail[rows] {
                    ui.add(egui::Label::new(RichText::new(line).font(font.clone())).truncate());
                }
            });
        });
        if hide {
            self.trail.clear();
        }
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
            "Einmal einrichten, dann kann Claude die Lieder sehen, die du unter „Angaben suchen und prüfen“ freigibst, und Vorschläge machen. Nötig ist Claude Code oder die Claude-App auf diesem Rechner; die Angaben zu den Liedern gehen dabei an Anthropic.",
            "Set it up once, then Claude can see the songs you hand over under \"Find and check details\" and make proposals. It needs Claude Code or the Claude app on this computer; the details of the songs are sent to Anthropic.",
        );
        ui.add(egui::Label::new(t).wrap());
        ui.add_space(8.0);
        part(ui, "1a. Claude Code", tr("Diesen Befehl einmal im Terminal ausführen:", "Run this command once in a terminal:"), &format!("claude mcp add --scope user consigliere -- {quoted} --mcp"));
        let json = serde_json::json!({"mcpServers": {"consigliere": {"command": program, "args": ["--mcp"]}}});
        let t = tr("Oder in der Claude-App unter Einstellungen → Entwickler → Konfiguration bearbeiten eintragen und die App neu starten:", "Or enter this in the Claude app under Settings → Developer → Edit config, and restart the app:");
        part(ui, tr("1b. Claude-App", "1b. Claude app"), t, &format!("{json:#}"));
        let ask = tr(
            "Sieh dir die Lieder an, die ich in Consigliere freigegeben habe. Prüfe Künstler, Titel und Jahr der unklaren. Schlage Kategorien, Film oder Serie, das Originalalbum und Titelbilder vor, wo sie fehlen oder von einem Sampler stammen. Erschien ein Lied nur als Single, schlage vor, das Album zu leeren. Ergänze zu jedem Lied ein bis zwei interessante Infos.",
            "Look at the songs I have handed over in Consigliere. Check artist, title and year of the unclear ones. Propose categories, film or series, the original album and covers where they are missing or come from a sampler. If a song came out as a single only, propose to empty the album. Add one or two interesting facts for every song.",
        );
        part(ui, tr("2. Claude bitten", "2. Ask Claude"), tr("Lieder freigeben, dann zum Beispiel:", "Hand over songs, then for example:"), ask);
    });
    stay
}

/// What the table shows.
struct Look<'a> {
    rows: &'a [Row],
    list: &'a [usize],
    free: bool,
    facts: &'a dyn Fn(&Row) -> usize,
    /// Loaded pictures by their link.
    covers: &'a HashMap<String, egui::TextureHandle>,
    loading: bool,
}

/// A value while it is typed. Returns whether to keep it when the typing is over.
fn typing(ui: &mut Ui, id: egui::Id, text: &mut String) -> Option<bool> {
    let new = ui.memory(|m| !m.has_focus(id)) && ui.ctx().read_response(id).is_none();
    let r = ui.add(egui::TextEdit::singleline(text).id(id).desired_width(ui.available_width() - 8.0));
    if new {
        r.request_focus();
    } else if r.lost_focus() {
        return Some(!ui.input(|i| i.key_pressed(egui::Key::Escape)));
    }
    None
}

enum Pressed {
    Take(usize),
    Load,
}

fn cover_cell(ui: &mut Ui, row: &Row, pictures: &HashMap<String, egui::TextureHandle>, free: bool, loading: bool) -> Option<Pressed> {
    let has = row.data.pictures > 0 || row.pics.is_some();
    let now = if has { tr("Das Lied hat schon ein Titelbild.", "The song has a cover already.") } else { tr("Das Lied hat noch kein Titelbild.", "The song has no cover yet.") };
    let offers = row.offers(offers::COVER);
    if offers.is_empty() {
        ui.label(RichText::new(if has { "✔" } else { "–" }).color(colors::faint())).on_hover_text(now);
        return None;
    }
    let mut pressed = None;
    ui.vertical(|ui| {
        ui.add_space(2.0);
        for (n, o) in offers.iter().take(MOST_COVERS).enumerate() {
            let Offer::Cover { link, picture } = o else { continue };
            if let Some(t) = pictures.get(link) {
                let button = egui::Button::image(egui::Image::new(t).fit_to_exact_size(egui::vec2(38.0, 38.0)));
                let r = ui.add_enabled(free, button).on_hover_ui(|ui| {
                    ui.add(egui::Image::new(t).max_size(egui::vec2(300.0, 300.0)));
                    ui.label(tr("Anklicken übernimmt dieses Bild.", "Click to take over this picture."));
                    ui.label(now);
                });
                if r.clicked() {
                    pressed = Some(Pressed::Take(n));
                }
                continue;
            }
            let failed = picture.as_ref().and_then(|a| a.as_ref().err());
            let hint = failed.map_or(tr("Lädt das vorgeschlagene Bild zum Ansehen", "Loads the proposed picture to look at").to_string(), |e| format!("{}: {e}", tr("Bild nicht geladen", "Picture not loaded")));
            let t = RichText::new(tr("Bild?", "Cover?"));
            let button = egui::Button::new(if failed.is_some() { t.color(colors::bad()) } else { t.strong() }).small();
            if ui.add_enabled(!loading, button).on_hover_text(format!("{hint}\n{link}\n{now}")).clicked() {
                pressed = Some(Pressed::Load);
            }
        }
    });
    pressed
}

fn check_table(ui: &mut Ui, look: Look, editing: &mut Option<(PathBuf, usize, String)>, act: &mut Option<Act>) {
    let Look { rows, list, free, facts, covers, loading } = look;
    let wide = |start: f32, least: f32| Width::initial(start).at_least(least).clip(true).resizable(true);
    TableBuilder::new(ui)
        .id_salt("checks")
        .striped(true)
        .auto_shrink(false)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Width::exact(90.0))
        .column(wide(140.0, 90.0))
        .column(wide(170.0, 100.0))
        .column(Width::exact(62.0))
        .column(wide(100.0, 70.0))
        .column(wide(124.0, 80.0))
        .column(wide(200.0, 80.0))
        .column(Width::exact(52.0))
        .column(Width::remainder().at_least(100.0).clip(true))
        .column(Width::exact(136.0))
        .header(20.0, |mut h| {
            let [genre, film, album, _] = [0, 1, 2, 3].map(offers::name);
            for t in [tr("Ergebnis", "Verdict"), tr("Künstler", "Artist"), tr("Titel", "Title"), tr("Jahr", "Year"), genre, film, album, tr("Bild", "Cover"), tr("Quelle", "Source"), ""] {
                h.col(|ui| {
                    ui.strong(t);
                });
            }
        })
        .body(|body| {
            body.heterogeneous_rows(list.iter().map(|&i| height(&rows[i])), |mut line| {
                let i = list[line.index()];
                let row = &rows[i];
                let state = row.verdict();
                line.col(|ui| {
                    let t = state.map_or(RichText::new(tr("offen", "open")).color(colors::faint()), |s| RichText::new(s.name()).color(state_color(s)));
                    let file = row.data.path.file_name().unwrap_or_default().to_string_lossy();
                    ui.label(t).on_hover_text(file);
                });
                let (names, proposals) = (row.check_values(), row.proposals());
                for f in 0..EXTRA + offers::COVER {
                    let (now, proposed) = match f.checked_sub(EXTRA) {
                        None => (names[f].as_str(), proposals[f].clone()),
                        Some(w) => (row.present(w), row.offers(w).iter().map(Offer::text).collect()),
                    };
                    let typed = editing.as_mut().filter(|e| e.0 == row.data.path && e.1 == f && free);
                    let here = typed.is_some();
                    let (_, cell) = line.col(|ui| match typed {
                        Some((_, _, text)) => {
                            if let Some(keep) = typing(ui, egui::Id::unique(("check edit", &row.data.path, f)), text) {
                                *act = Some(Act::Typed(i, keep));
                            }
                        }
                        None => {
                            let hint = if f == EXTRA + offers::ALBUM {
                                tr("Doppelklick: ändern oder leeren, etwa bei einer reinen Single. Nur der Albumname ändert sich.", "Double click: edit or empty, such as for a song that was only a single. Only the album name changes.")
                            } else {
                                tr("Doppelklick: ändern", "Double click: edit")
                            };
                            match value(ui, now, f < EXTRA, &proposed, hint, free, f == EXTRA + offers::ALBUM) {
                                Some(Click::Take(n)) => *act = Some(Act::Take(i, f, n)),
                                Some(Click::Empty) => *act = Some(Act::NoAlbum(i)),
                                None => {}
                            }
                        }
                    });
                    if cell.double_clicked() && free && !here {
                        *act = Some(Act::Edit(i, f));
                    }
                }
                line.col(|ui| match cover_cell(ui, row, covers, free, loading) {
                    Some(Pressed::Take(n)) => *act = Some(Act::Take(i, EXTRA + offers::COVER, n)),
                    Some(Pressed::Load) => *act = Some(Act::Show(i)),
                    None => {}
                });
                line.col(|ui| {
                    ui.vertical(|ui| {
                        ui.add_space(2.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut sources: Vec<&(String, String)> = Vec::new();
                        match row.check.as_ref().map(|c| &c.answer) {
                            Some(Ok(f)) if state != Some(State::Changed) => sources.extend(&f.sources),
                            Some(Err(e)) if state == Some(State::Failed) => {
                                ui.add(egui::Label::new(RichText::new(e).size(12.0)).truncate()).on_hover_text(e);
                            }
                            _ => {}
                        }
                        for s in row.extra_sources() {
                            if !sources.contains(&s) {
                                sources.push(s);
                            }
                        }
                        let all = sources.iter().map(|s| s.0.as_str()).collect::<Vec<_>>().join("\n");
                        for (text, url) in sources {
                            if url.is_empty() {
                                ui.add(egui::Label::new(RichText::new(text).size(12.0)).truncate()).on_hover_text(&all);
                                continue;
                            }
                            let link = egui::Label::new(RichText::new(text).color(colors::link()).size(12.0)).truncate().sense(egui::Sense::click());
                            if ui.add(link).on_hover_text(&all).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                *act = Some(Act::Browse(url.clone()));
                            }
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
                        let open = matches!(state, Some(State::Doubt | State::Unknown | State::Changed)) || row.has_offers();
                        if open && ui.button(tr("Stimmt so", "It's right")).on_hover_text(hint).clicked() {
                            *act = Some(Act::Keep(i));
                        }
                    });
                });
            });
        });
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fields;
    use eframe::App as _;
    use egui::{Event, Key, PointerButton, Pos2};

    /// Draws one frame and returns where a text is on the screen.
    pub fn frame(ctx: &egui::Context, a: &mut App, time: &mut f64, events: Vec<Event>, text: &str) -> Option<Pos2> {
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
        let mut enter = |a: &mut App, old: &str, typed: Vec<Event>, last: Key| {
            let pos = (0..4).filter_map(|_| frame(&ctx, a, &mut time, Vec::new(), old)).last().expect("the value is shown");
            let click = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(pos)], vec![click(true)], vec![click(false)], vec![click(true)], vec![click(false)], vec![], typed, vec![key(last)], vec![], vec![]] {
                frame(&ctx, a, &mut time, events, "");
            }
            assert!(matches!(&a.dialog, Some(Dialog::Check(v)) if v.editing.is_none()));
        };
        let mut edit = |a: &mut App, old: &str, last: Key| enter(a, old, vec![Event::Text(" neu".into())], last);
        edit(&mut a, "Altes Lied", Key::Escape);
        assert_eq!(a.rows[1].values[fields::TITLE], "Altes Lied");
        edit(&mut a, "Altes Lied", Key::Enter);
        assert_eq!(a.rows[1].values[fields::TITLE], "Altes Lied neu");
        a.rows[1].values[fields::FILM] = "Alter Film".into();
        edit(&mut a, "Alter Film", Key::Enter);
        assert_eq!(a.rows[1].values[fields::FILM], "Alter Film neu");
        a.rows[1].values[fields::ALBUM] = "Altes Album".into();
        edit(&mut a, "Altes Album", Key::Escape);
        assert_eq!(a.rows[1].values[fields::ALBUM], "Altes Album");
        edit(&mut a, "Altes Album", Key::Enter);
        assert_eq!(a.rows[1].values[fields::ALBUM], "Altes Album neu");
        // Emptied, the way a person does it.
        let all = Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        enter(&mut a, "Altes Album neu", vec![all, key(Key::Delete)], Key::Enter);
        assert_eq!(a.rows[1].values[fields::ALBUM], "");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_x_empties_the_album() {
        let (dir, _) = crate::tags::tests::samples("emptied");
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        a.page = crate::app::Page::Restructure;
        a.rows[0].values[fields::ALBUM].clear();
        a.rows[1].values[fields::ALBUM] = "Sampler mit einem wirklich sehr langen Namen, Folge 12".into();
        let mut want = a.rows[1].values.clone();
        want[fields::ALBUM].clear();
        a.open_check(&[0, 1]);
        let mut time = 1.0;
        // The window itself has a drawn cross, so the only one with this text is the album's.
        let pos = (0..4).filter_map(|_| frame(&ctx, &mut a, &mut time, Vec::new(), "✖")).last().expect("the button is shown");
        let click = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![Event::PointerMoved(pos)], vec![click(true)], vec![click(false)], vec![]] {
            frame(&ctx, &mut a, &mut time, events, "");
        }
        assert_eq!(a.rows[1].values, want);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_single_needs_no_album() {
        let (dir, files) = crate::tags::tests::samples("single");
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        let album = EXTRA + offers::ALBUM;
        let mut others = Vec::new();
        for text in ["Sampler", ""] {
            for r in &mut a.rows {
                r.values[fields::TRACK] = "3".into();
                assert!(r.type_value(album, text));
            }
            a.save(&ctx, crate::app::What::Both);
            crate::app::tests::wait(&mut a);
            assert_eq!(a.log, Vec::<String>::new());
            for f in &files {
                let d = crate::tags::read(f).unwrap();
                assert_eq!(d.values[fields::ALBUM], text, "{}", f.display());
                // Nothing else goes with it.
                let rest: Vec<String> = d.values.iter().enumerate().filter(|(i, _)| *i != fields::ALBUM).map(|(_, v)| v.clone()).collect();
                others.push(rest);
            }
        }
        let (before, after) = others.split_at(files.len());
        assert_eq!(before, after);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
