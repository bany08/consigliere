//! Window with everything about one song: records it is on, an article, and searches on the web.

use eframe::egui::{self, RichText, Ui};
use egui_extras::{Column as Width, TableBuilder};

use super::colors;
use super::caption;
use crate::app::{App, Lookup, Row};
use crate::i18n::tr;
use crate::online::{self, Appearance, Article};
use crate::fields;
use crate::quiz::{self, Fact};

enum Take {
    Year(String),
    Record(Appearance),
}

impl App {
    pub(super) fn lookup_view(&mut self, ui: &mut Ui, l: &mut Lookup) -> bool {
        let Some(i) = self.rows.iter().position(|r| r.data.path == l.path) else { return false };
        let ctx = ui.ctx().clone();
        let mut stay = true;
        let mut go = None;
        egui::Panel::bottom("lookup buttons").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(i > 0, egui::Button::new(tr("◀ Voriges Lied", "◀ Previous song"))).clicked() {
                    go = Some(i.wrapping_sub(1));
                }
                if ui.add_enabled(i + 1 < self.rows.len(), egui::Button::new(tr("Nächstes Lied ▶", "Next song ▶"))).clicked() {
                    go = Some(i + 1);
                }
                if ui.button(tr("Schließen", "Close")).clicked() {
                    stay = false;
                }
                ui.label(RichText::new(tr("In die Datei kommen die Änderungen mit „Aktualisieren“ (F8).", "\"Update\" (F8) writes the changes to the file.")).size(11.5).weak());
            });
        });
        // A running job refers to the values in the list.
        let free = !self.busy();
        ui.add_enabled_ui(free, |ui| {
            if song_fields(ui, &mut self.rows[i]) {
                go = Some(i);
            }
        });
        ui.separator();
        self.web_search(ui, l);
        ui.separator();
        let (mut take, mut page) = (None, None);
        let doing = self.net.as_ref().and_then(|j| j.doing.as_ref()).map(|d| d.0.clone()).unwrap_or_default();
        // Columns do not end at the buttons by themselves.
        let height = ui.available_height() - 26.0;
        ui.columns(2, |ui| {
            for u in ui.iter_mut() {
                u.set_max_height(height);
            }
            caption(&mut ui[0], tr("Erschienen auf (MusicBrainz), das Älteste zuerst", "Released on (MusicBrainz), oldest first"));
            records(&mut ui[0], l, &doing, height, free, &mut take);
            caption(&mut ui[1], tr("Über das Lied (Wikipedia)", "About the song (Wikipedia)"));
            let ideas = self.share.facts(&l.path);
            let shown = l.facts.len() + ideas.len();
            let below = if shown == 0 { 34.0 } else { (height * 0.5).min(40.0 + 100.0 * shown as f32) };
            article(&mut ui[1], l, &doing, height - below, &mut page);
            ui[1].add_space(4.0);
            ui[1].add_enabled_ui(free, |ui| {
                let mut decided = None;
                let mut changed = facts(ui, l, below, &ideas, &mut decided);
                match decided {
                    Some(Decision::Browse(url)) => page = Some(url),
                    Some(Decision::Take(n, f)) => {
                        l.facts.push(f);
                        changed = true;
                        self.fact_decided(n);
                    }
                    Some(Decision::Drop(n)) => self.fact_decided(n),
                    None => {}
                }
                if changed {
                    quiz::set_facts(&mut self.rows[i].user, &l.facts);
                    self.rows[i].result = None;
                }
            });
        });
        if let Some(p) = page {
            self.browse(&p);
        }
        match take {
            Some(Take::Year(y)) => self.rows[i].take_year(&y),
            Some(Take::Record(a)) => self.rows[i].take_record(&a),
            None => {}
        }
        if let Some(n) = go {
            self.cursor.0 = n;
            self.scroll_to = Some(n);
            self.selected = std::collections::BTreeSet::from([n]);
            self.look_up(&ctx, n);
        }
        stay
    }

    fn web_search(&mut self, ui: &mut Ui, l: &mut Lookup) {
        ui.horizontal(|ui| {
            ui.label(tr("Im Internet", "On the web"));
            ui.add(egui::TextEdit::singleline(&mut l.words).desired_width(260.0));
            let language = if self.s.english { "en" } else { "de" };
            let wiki = format!("https://{language}.wikipedia.org/w/index.php?search=");
            for (name, start, extra, hint) in [
                (tr("Google: Original", "Google: original"), "https://www.google.com/search?q=", tr("Original erschienen Jahr Album", "original release year album"), tr("Sucht nach der ersten Veröffentlichung", "Searches for the first release")),
                (tr("Google: Wissenswertes", "Google: background"), "https://www.google.com/search?q=", tr("Lied Hintergrund Bedeutung", "song background meaning"), tr("Sucht nach Hintergründen und Besonderheiten", "Searches for background and trivia")),
                ("Wikipedia", wiki.as_str(), "", ""),
                ("Discogs", "https://www.discogs.com/search/?q=", "", tr("Verzeichnis alter und neuer Platten", "Directory of old and new records")),
                ("YouTube", "https://www.youtube.com/results?search_query=", "", ""),
            ] {
                let button = ui.add_enabled(!l.words.trim().is_empty(), egui::Button::new(name));
                let button = if hint.is_empty() { button } else { button.on_hover_text(hint) };
                if button.clicked() {
                    self.browse(&online::address(start, &format!("{} {extra}", l.words)));
                }
            }
        });
    }

    /// Opens a page in the browser of this computer.
    pub(super) fn browse(&mut self, url: &str) {
        if let Err(e) = open::that_detached(url) {
            self.status = format!("{}: {e}", tr("Lässt sich nicht öffnen", "Cannot be opened"));
        }
    }
}

/// The values the quiz uses. Returns whether to search again.
fn song_fields(ui: &mut Ui, row: &mut Row) -> bool {
    let year = row.year_field();
    let mut again = false;
    ui.horizontal(|ui| {
        for (f, name, w) in [(fields::TITLE, tr("Titel", "Title"), 200.0), (fields::ARTIST, tr("Künstler", "Artist"), 170.0), (year, tr("Jahr", "Year"), 48.0), (fields::ALBUM, "Album", 190.0)] {
            ui.label(name);
            let color = if row.values[f] != row.data.values[f] { colors::changed() } else { colors::text() };
            if ui.add(egui::TextEdit::singleline(&mut row.values[f]).desired_width(w).text_color(color)).changed() {
                row.result = None;
            }
        }
        again = ui.button("⟳").on_hover_text(tr("Mit diesem Titel und Künstler noch einmal suchen", "Search again with this title and artist")).clicked();
    });
    again
}

/// `doing` is what the program is busy with right now.
fn waiting(ui: &mut Ui, doing: &str) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.add(egui::Label::new(if doing.is_empty() { tr("Wird gesucht …", "Searching …") } else { doing }).wrap());
    });
}

fn failed(ui: &mut Ui, e: &str) {
    ui.add(egui::Label::new(RichText::new(e).color(colors::bad())).wrap());
}

fn records(ui: &mut Ui, l: &Lookup, doing: &str, mut height: f32, free: bool, take: &mut Option<Take>) {
    let (list, first) = match &l.records {
        None => return waiting(ui, doing),
        Some(Err(e)) => return failed(ui, e),
        Some(Ok(r)) if r.list.is_empty() && !r.partial => {
            ui.add(egui::Label::new(tr("Nichts gefunden. Hilft vielleicht eine andere Schreibweise oben?", "Nothing found. Maybe another spelling above helps?")).wrap());
            return;
        }
        Some(Ok(r)) => {
            if r.partial {
                let t = tr("Der Dienst ist überlastet, die Liste ist unvollständig. Ältere Veröffentlichungen können fehlen; ⟳ fragt noch einmal.", "The service is busy, the list is incomplete. Older releases may be missing; ⟳ asks again.");
                failed(ui, t);
                height -= 50.0;
            }
            (&r.list, r.first.map(|y| y.to_string()))
        }
    };
    // Only marked if it is certain which release was the first.
    let album = first.as_ref().and_then(|y| list.iter().position(|a| a.is_album() && a.year() >= y.as_str()));
    let w = ui.available_width();
    TableBuilder::new(ui)
        .id_salt("records")
        .striped(true)
        .auto_shrink(false)
        .max_scroll_height(height)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Width::exact(38.0))
        .column(Width::initial((w - 252.0).max(80.0)).clip(true).resizable(true))
        .column(Width::initial(74.0).clip(true).resizable(true))
        .column(Width::remainder())
        .body(|body| {
            body.rows(23.0, list.len(), |mut line| {
                let n = line.index();
                let a = &list[n];
                let original = first.as_deref() == Some(a.year()) && !a.is_sampler() || album == Some(n);
                let style = |t: &str| {
                    let t = RichText::new(t);
                    if original { t.strong().color(colors::good()) } else { t }
                };
                line.col(|ui| {
                    ui.label(style(a.year()));
                });
                line.col(|ui| {
                    ui.add(egui::Label::new(style(&a.title)).truncate()).on_hover_text(format!("{}\n{}\n{}", a.title, a.artist, a.date));
                });
                line.col(|ui| {
                    ui.add(egui::Label::new(RichText::new(a.kind()).weak()).truncate());
                });
                line.col(|ui| {
                    ui.add_enabled_ui(free, |ui| {
                        let hint = tr("Nur das Jahr übernehmen, das Album bleibt", "Take only the year, the album stays");
                        if ui.small_button(tr("Jahr", "Year")).on_hover_text(hint).clicked() {
                            *take = Some(Take::Year(a.year().to_string()));
                        }
                        let hint = tr(
                            "Album und Jahr dieser Veröffentlichung übernehmen. Track, Disc und Albumkünstler werden angepasst, falls sie ausgefüllt sind. Das Titelbild bleibt.",
                            "Take album and year of this release. Track, disc and album artist are adjusted if they are filled in. The cover stays.",
                        );
                        if ui.small_button(tr("Album + Jahr", "Album + year")).on_hover_text(hint).clicked() {
                            *take = Some(Take::Record(a.clone()));
                        }
                    });
                });
            });
        });
}

/// What to do with a fact Claude proposes.
enum Decision {
    Take(usize, Fact),
    Drop(usize),
    Browse(String),
}

fn idea(ui: &mut Ui, n: usize, f: &Fact, decided: &mut Option<Decision>) {
    egui::Frame::new().fill(colors::label()).inner_margin(5).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(tr("Vorschlag von Claude", "Proposal by Claude")).size(11.5).color(colors::changed())));
        ui.add(egui::Label::new(&f.text).wrap());
        ui.horizontal(|ui| {
            if ui.button(tr("Übernehmen", "Take over")).clicked() {
                *decided = Some(Decision::Take(n, f.clone()));
            }
            if ui.button(tr("Verwerfen", "Drop")).clicked() {
                *decided = Some(Decision::Drop(n));
            }
            if ui.add(egui::Label::new(RichText::new(&f.source).color(colors::link()).size(11.5)).truncate().sense(egui::Sense::click())).on_hover_text(&f.source).clicked() {
                *decided = Some(Decision::Browse(f.source.clone()));
            }
        });
    });
    ui.add_space(4.0);
}

/// Own facts for the online quiz and those Claude proposes. Returns whether the own ones changed.
fn facts(ui: &mut Ui, l: &mut Lookup, height: f32, ideas: &[(usize, Fact)], decided: &mut Option<Decision>) -> bool {
    let link = match &l.article {
        Some(Ok(Some(a))) => a.url.clone(),
        _ => String::new(),
    };
    let mut changed = false;
    ui.horizontal(|ui| {
        caption(ui, tr("Eigene Infos fürs Online-Quiz", "Own facts for the online quiz"));
        let hint = tr("Bitte in eigenen Worten. Der Link zum Artikel wird als Quelle vorgeschlagen.", "In your own words, please. The link to the article is suggested as the source.");
        if ui.small_button(tr("➕ Info", "➕ Fact")).on_hover_text(hint).clicked() {
            l.facts.push(Fact { text: String::new(), source: link });
        }
    });
    if l.facts.is_empty() && ideas.is_empty() {
        return false;
    }
    let mut remove = None;
    egui::ScrollArea::vertical().id_salt("facts").auto_shrink(false).max_height(height - 30.0).show(ui, |ui| {
        for (n, f) in ideas {
            idea(ui, *n, f, decided);
        }
        for (n, f) in l.facts.iter_mut().enumerate() {
            ui.push_id(n, |ui| {
                let hint = tr("Info in eigenen Worten", "Fact in your own words");
                changed |= ui.add(egui::TextEdit::multiline(&mut f.text).desired_rows(2).desired_width(f32::INFINITY).hint_text(hint)).changed();
                ui.horizontal(|ui| {
                    ui.label(tr("Quelle", "Source"));
                    let w = (ui.available_width() - 100.0).max(60.0);
                    changed |= ui.add(egui::TextEdit::singleline(&mut f.source).desired_width(w).hint_text("https://")).changed();
                    ui.label(RichText::new(format!("{}/{}", f.text.chars().count(), quiz::LONGEST_FACT)).size(11.5).weak());
                    if ui.small_button("✖").on_hover_text(tr("Diese Info entfernen", "Remove this fact")).clicked() {
                        remove = Some(n);
                    }
                });
                if let Some(p) = f.problem() {
                    failed(ui, p);
                }
                ui.add_space(4.0);
            });
        }
    });
    if let Some(n) = remove {
        l.facts.remove(n);
        changed = true;
    }
    changed
}

fn article(ui: &mut Ui, l: &Lookup, doing: &str, height: f32, page: &mut Option<String>) {
    let a: &Article = match &l.article {
        None => return waiting(ui, doing),
        Some(Err(e)) => return failed(ui, e),
        Some(Ok(None)) => {
            ui.add(egui::Label::new(tr("Kein Artikel über dieses Lied gefunden. Die Knöpfe oben suchen im Internet weiter.", "No article about this song found. The buttons above search the web.")).wrap());
            return;
        }
        Some(Ok(Some(a))) => a,
    };
    egui::ScrollArea::vertical().id_salt("article").auto_shrink(false).max_height(height).show(ui, |ui| ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
        for part in a.text.lines().map(str::trim).filter(|t| !t.is_empty()) {
            let heading = part.starts_with("==");
            let t = RichText::new(part.trim_matches('=').trim());
            ui.add(egui::Label::new(if heading { t.strong() } else { t }).wrap().selectable(true));
        }
        ui.separator();
        if ui.link(format!("{}: „{}“, Wikipedia, CC BY-SA 4.0", tr("Quelle", "Source"), a.title)).clicked() {
            *page = Some(a.url.clone());
        }
    }));
}
