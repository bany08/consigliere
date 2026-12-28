//! Left side: folder tree, file type, favourites and filter.

use std::path::{Path, PathBuf};

use eframe::egui::containers::menu::{MenuButton, MenuConfig};
use eframe::egui::{self, collapsing_header::CollapsingState, Ui};

use super::colors;
use super::{caption, pick_folder, variable_menu};
use crate::app::{natural, App, Confirmed, Page};
use crate::filter::{self, operator_help, Preset, Rule, OPERATORS};
use crate::i18n::tr;
use crate::mask::{self, Kind};
use crate::tags::TYPES;

/// Examples and rules for the filter.
fn filter_help(ui: &mut Ui) {
    ui.set_width(400.0);
    caption(ui, tr("Beispiele", "Examples"));
    egui::Grid::new("filter help").num_columns(4).spacing([14.0, 3.0]).show(ui, |ui| {
        for t in [tr("Ziel", "Aim"), tr("Feld", "Field"), tr("Vergleich", "Compare"), tr("Wert", "Value")] {
            ui.weak(t);
        }
        ui.end_row();
        for (aim, r) in filter::examples() {
            ui.label(aim);
            ui.monospace(&r.field);
            ui.monospace(&r.op);
            if r.value.is_empty() {
                ui.weak(tr("leer lassen", "leave empty"));
            } else {
                ui.monospace(&r.value);
            }
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    for t in [
        tr("Das Feld über den Knopf % am Anfang der Zeile wählen.", "Choose the field with the % button at the start of the row."),
        tr("Beim Vergleich ? steht * für beliebigen Text, und Groß- und Kleinschreibung ist egal. Bei = muss alles genau stimmen.", "With ? the * stands for any text, upper or lower case does not matter. With = everything has to be exact."),
        tr("Mehrere Zeilen: „und“ gehört enger zusammen als „oder“.", "Several rows: \"and\" binds stronger than \"or\"."),
    ] {
        ui.add(egui::Label::new(t).wrap());
    }
}

fn roots() -> Vec<(String, PathBuf)> {
    let mut v = Vec::new();
    if let Some(m) = dirs::audio_dir().filter(|p| p.is_dir()) {
        v.push((format!("♫ {}", tr("Musik", "Music")), m));
    }
    if let Some(h) = dirs::home_dir() {
        v.push((format!("🏠 {}", tr("Eigene Dateien", "Home")), h));
    }
    if cfg!(windows) {
        v.extend(('A'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))).filter(|p| p.is_dir()).map(|p| (format!("🖴 {}", p.display()), p)));
        return v;
    }
    let user = std::env::var("USER").unwrap_or_default();
    for base in [format!("/media/{user}"), format!("/run/media/{user}"), "/Volumes".into(), "/mnt".into()] {
        for e in std::fs::read_dir(base).into_iter().flatten().flatten().filter(|e| e.path().is_dir()) {
            v.push((format!("🖴 {}", e.file_name().to_string_lossy()), e.path()));
        }
    }
    v.push((format!("🖴 {}", tr("Dateisystem", "File system")), "/".into()));
    v
}

fn children(folder: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.') && e.path().is_dir())
        .map(|e| e.path())
        .collect();
    v.sort_by(|a, b| natural(&a.to_string_lossy(), &b.to_string_lossy()));
    v
}

/// Table of filter rows; also used by the library. Returns whether Enter was pressed in a row.
pub fn rules_editor(ui: &mut Ui, id: &str, rules: &mut Vec<Rule>) -> bool {
    let mut remove = None;
    let mut entered = false;
    let count = rules.len();
    for (i, r) in rules.iter_mut().enumerate() {
        ui.push_id((id, i), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                variable_menu(ui, &mut r.field);
                let room = (ui.available_width() - 92.0).max(80.0);
                let field = ui.add(egui::TextEdit::singleline(&mut r.field).desired_width(room * 0.45).hint_text(tr("Feld", "Field")));
                egui::ComboBox::from_id_salt("op").width(40.0).selected_text(&r.op).show_ui(ui, |ui| {
                    for op in OPERATORS {
                        ui.selectable_value(&mut r.op, op.to_string(), format!("{op}   {}", operator_help(op)));
                    }
                });
                let value = ui.add(egui::TextEdit::singleline(&mut r.value).desired_width(room * 0.5).hint_text(tr("Wert", "Value")));
                entered |= (field.lost_focus() || value.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.small_button("✖").clicked() {
                    remove = Some(i);
                }
            });
            if i + 1 < count {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.radio_value(&mut r.or, false, tr("und", "and"));
                    ui.radio_value(&mut r.or, true, tr("oder", "or"));
                });
            }
        });
    }
    if let Some(i) = remove {
        rules.remove(i);
    }
    if rules.is_empty() || ui.small_button(tr("➕ Zeile", "➕ Row")).clicked() {
        rules.push(Rule::default());
    }
    entered
}

impl App {
    pub(super) fn left(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.add_enabled_ui(!self.busy(), |ui| {
            egui::Panel::bottom("folder options").show_separator_line(true).show(ui, |ui| self.folder_options(ui));
            let mut chosen = None;
            egui::Frame::new().fill(colors::list()).inner_margin(4).show(ui, |ui| {
                egui::ScrollArea::both().auto_shrink(false).id_salt("folder tree").show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (name, path) in roots() {
                        self.branch(ui, &name, &path, true, &mut chosen);
                    }
                });
            });
            self.reveal = false;
            if let Some(p) = chosen {
                if self.s.auto_scan && matches!(self.page, Page::Edit | Page::Clips) {
                    self.guarded(&ctx, Confirmed::OpenFolder(p));
                } else {
                    self.set_folder(p);
                }
            }
        });
    }

    fn branch(&mut self, ui: &mut Ui, name: &str, path: &Path, top: bool, chosen: &mut Option<PathBuf>) {
        let id = egui::Id::unique(("folder", name.len() * usize::from(top), path));
        let list = self.folders.entry(path.to_path_buf()).or_insert_with(|| children(path)).clone();
        let current = self.s.folder == path;
        if list.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                if ui.selectable_label(current, format!("🗀 {name}")).clicked() {
                    *chosen = Some(path.to_path_buf());
                }
            });
            return;
        }
        let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
        // Only the first root that contains the folder is opened.
        let first = !top || roots().iter().find(|(_, r)| self.s.folder.starts_with(r)).is_some_and(|(n, _)| n == name);
        if self.reveal && first && !current && self.s.folder.starts_with(path) {
            state.set_open(true);
        }
        state
            .show_header(ui, |ui| {
                let label = if top { name.to_string() } else { format!("🗀 {name}") };
                let r = ui.selectable_label(current, label);
                if self.reveal && current {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
                if r.clicked() {
                    *chosen = Some(path.to_path_buf());
                }
            })
            .body(|ui| {
                for p in list {
                    let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.branch(ui, &n, &p, false, chosen);
                }
            });
    }

    fn folder_options(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.add_space(4.0);
        let all = tr("Alle Musikdateien", "All music files");
        let before = self.s.file_type;
        let name = |n: usize| if n == 0 { all } else { TYPES[n - 1].0 };
        egui::ComboBox::from_id_salt("type").width(ui.available_width()).selected_text(name(self.s.file_type)).show_ui(ui, |ui| {
            for n in 0..=TYPES.len() {
                ui.selectable_value(&mut self.s.file_type, n, name(n));
            }
        });
        if self.s.file_type != before && self.s.auto_scan {
            self.read_again(&ctx);
        } else if self.lists_folder() && self.s.file_type != self.type_used && ui.button(tr("Dateityp anwenden", "Apply file type")).clicked() {
            self.read_again(&ctx);
        }
        caption(ui, tr("Gehe zu Ordner", "Go to folder"));
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.goto).desired_width(ui.available_width() - 62.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let p = PathBuf::from(self.goto.trim());
                if p.is_dir() {
                    self.guarded(&ctx, Confirmed::OpenFolder(p));
                } else {
                    self.status = tr("Diesen Ordner gibt es nicht.", "This folder does not exist.").into();
                }
            }
            if ui.button("🗁").on_hover_text(tr("Ordner auswählen", "Choose folder")).clicked() {
                if let Some(p) = pick_folder(&self.s.folder) {
                    self.guarded(&ctx, Confirmed::OpenFolder(p));
                }
            }
            ui.menu_button("♥", |ui| {
                if ui.button(tr("Diesen Ordner merken", "Add this folder")).clicked() && !self.s.favourites.contains(&self.s.folder) {
                    self.s.favourites.push(self.s.folder.clone());
                }
                if ui.button(tr("Diesen Ordner vergessen", "Remove this folder")).clicked() {
                    self.s.favourites.retain(|f| *f != self.s.folder);
                }
                ui.separator();
                for f in self.s.favourites.clone() {
                    if ui.button(f.to_string_lossy()).clicked() {
                        self.guarded(&ctx, Confirmed::OpenFolder(f));
                    }
                }
            })
            .response
            .on_hover_text(tr("Lieblingsordner", "Favourite folders"));
        });
        self.mask_field(ui);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.s.sub_folders, tr("Unterordner", "Sub folders"));
            ui.checkbox(&mut self.s.auto_scan, tr("Gleich einlesen", "Auto scan"));
        });
        if !self.show_filter {
            return;
        }
        ui.separator();
        self.filter_field(ui);
        ui.add_space(4.0);
    }

    /// These pages show the songs of the folder.
    fn lists_folder(&self) -> bool {
        matches!(self.page, Page::Edit | Page::Clips)
    }

    fn read_again(&mut self, ctx: &egui::Context) {
        if self.lists_folder() {
            self.guarded(ctx, Confirmed::Scan);
        }
    }

    fn filter_field(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // Switched on or off, chosen or cleared: that counts at once.
        let mut switched = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            switched = ui.toggle_value(&mut self.s.filter_on, tr("⏷ Filter an", "⏷ Use filter")).on_hover_text(tr("Filter ein- und ausschalten", "Switch the filter on and off")).clicked();
            switched |= self.filter_presets(ui);
            if ui.button("✖").on_hover_text(tr("Filter leeren", "Clear filter")).clicked() {
                self.s.filters = vec![Rule::default()];
                self.s.filter_on = false;
                switched = true;
            }
            ui.menu_button("?", filter_help).response.on_hover_ui(filter_help);
        });
        let entered = egui::ScrollArea::vertical().max_height(170.0).id_salt("filter").show(ui, |ui| rules_editor(ui, "filter", &mut self.s.filters)).inner;
        let (words, problem) = (filter::describe(&self.s.filters), filter::problem(&self.s.filters));
        let small = |t: String, c| egui::Label::new(egui::RichText::new(t).size(11.5).color(c)).wrap();
        if let Some(p) = &problem {
            ui.add(small(p.clone(), colors::bad()));
        } else if !words.is_empty() {
            let (head, color) = if self.s.filter_on { (tr("Nur Lieder:", "Only songs:"), colors::changed()) } else { (tr("Filter ist aus. Eingestellt:", "Filter is off. Set to:"), colors::faint()) };
            ui.add(small(format!("{head} {words}"), color));
        }
        if !self.lists_folder() {
            return;
        }
        let waiting = self.filter_now() != self.filter_used;
        let mut go = false;
        if words.is_empty() {
            // Only if the person kept the unsaved list when the filter was cleared.
            go = waiting && ui.button(tr("Wieder alle Lieder zeigen", "Show all songs again")).clicked();
        } else if waiting || !self.s.filter_on {
            let button = ui.add_enabled(problem.is_none(), egui::Button::new(tr("Filter anwenden (Eingabetaste)", "Apply filter (Enter)")));
            if button.clicked() || (entered && problem.is_none()) {
                self.s.filter_on = true;
                go = true;
            }
        }
        if (go || switched) && problem.is_none() && self.filter_now() != self.filter_used {
            self.read_again(&ctx);
        }
    }

    /// Why the list is empty although there may be music in the folder.
    pub(super) fn nothing_fits(&self) -> Option<String> {
        let mut why = Vec::new();
        if let Some(n) = self.type_used.checked_sub(1) {
            why.push(format!("{} {}", tr("Dateityp", "File type"), TYPES[n].0));
        }
        for (hides, name) in [(!mask::describe(&self.mask_used).is_empty(), tr("Dateimaske", "File mask")), (!self.filter_used.is_empty(), "Filter")] {
            if hides {
                why.push(name.to_string());
            }
        }
        let text = tr("Keine Datei in diesem Ordner passt zu: #.\nLinks unten lässt sich das ändern oder ausschalten.", "No file in this folder fits: #.\nThis can be changed or switched off at the lower left.");
        (!why.is_empty()).then(|| text.replace('#', &why.join(" + ")))
    }

    /// Reads the folder again with the mask as it is now.
    fn use_mask(&mut self, ctx: &egui::Context) {
        if self.s.mask != self.mask_used {
            self.read_again(ctx);
        }
    }

    fn mask_field(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        caption(ui, tr("Dateimaske: nur bestimmte Dateinamen", "File mask: only certain filenames"));
        let (mut go, mut picked) = (false, false);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let hint = tr("zum Beispiel live; !remix", "for example live; !remix");
            let r = ui.add(egui::TextEdit::singleline(&mut self.s.mask).desired_width(ui.available_width() - 62.0).hint_text(hint));
            go = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            picked = self.mask_menu(ui);
            if ui.add_enabled(!self.s.mask.is_empty(), egui::Button::new("✖")).on_hover_text(tr("Maske leeren, alle Dateien zeigen", "Clear the mask, show all files")).clicked() {
                self.s.mask.clear();
                picked = true;
            }
        });
        let words = mask::describe(&self.s.mask);
        let waiting = self.lists_folder() && self.s.mask != self.mask_used;
        if !words.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(words).size(11.5).color(colors::changed())).wrap());
        }
        if waiting && ui.button(tr("Maske anwenden (Eingabetaste)", "Apply mask (Enter)")).clicked() {
            go = true;
        }
        if go || picked {
            self.use_mask(&ctx);
        }
    }

    /// Helps to write a mask. Returns whether a complete one was chosen.
    fn mask_menu(&mut self, ui: &mut Ui) -> bool {
        let mut picked = false;
        let config = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let menu = MenuButton::new("★").config(config).ui(ui, |ui| {
            ui.set_width(330.0);
            caption(ui, tr("Zusammenstellen: Der Dateiname …", "Put together: the filename …"));
            let id = egui::Id::unique("mask word");
            let mut word: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let hint = tr("Wort", "Word");
                ui.add(egui::TextEdit::singleline(&mut word).desired_width(82.0).hint_text(hint));
                for k in Kind::ALL {
                    if ui.add_enabled(!mask::entry(k, &word).is_empty(), egui::Button::new(k.name()).frame_when_inactive(true)).on_disabled_hover_text(tr("Erst links ein Wort eintippen", "First type a word on the left")).clicked() {
                        mask::add(&mut self.s.mask, &mask::entry(k, &word));
                        word.clear();
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(id, word));
            let words = mask::describe(&self.s.mask);
            if !words.is_empty() {
                ui.add(egui::Label::new(egui::RichText::new(words).color(colors::changed())).wrap());
                if ui.add(egui::Button::new(tr("Anwenden", "Apply")).frame_when_inactive(true)).clicked() {
                    picked = true;
                }
            }
            ui.separator();
            caption(ui, tr("Fertige Masken", "Ready-made masks"));
            for (name, m) in mask::examples() {
                if ui.add(egui::Button::new(name).right_text(egui::RichText::new(m).weak()).frame_when_inactive(false).min_size(egui::vec2(ui.available_width(), 0.0))).clicked() {
                    self.s.mask = m.into();
                    picked = true;
                }
            }
            ui.separator();
            caption(ui, tr("Eigene Masken", "Own masks"));
            let mut remove = None;
            for (i, m) in self.s.masks.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("✖").on_hover_text(tr("Vergessen", "Forget")).clicked() {
                        remove = Some(i);
                    }
                    if ui.button(m).on_hover_text(mask::describe(m)).clicked() {
                        self.s.mask.clone_from(m);
                        picked = true;
                    }
                });
            }
            if let Some(i) = remove {
                self.s.masks.remove(i);
            }
            let new = self.s.mask.trim();
            let can = !mask::describe(new).is_empty() && !self.s.masks.iter().any(|m| m == new);
            if ui.add_enabled(can, egui::Button::new(tr("Diese Maske merken", "Save this mask")).frame_when_inactive(true)).clicked() {
                self.s.masks.push(new.to_string());
            }
            ui.separator();
            caption(ui, tr("Schreibweise", "How to write it"));
            egui::Grid::new("mask help").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                for (code, text) in [
                    ("live", tr("enthält „live“, egal ob groß oder klein", "contains \"live\", upper or lower case")),
                    ("live; mix", tr("das eine oder das andere", "one or the other")),
                    ("!live", tr("nur Namen ohne „live“", "only names without \"live\"")),
                    ("01*", tr("beginnt mit 01; * steht für beliebigen Text", "begins with 01; * stands for any text")),
                    ("?? *", tr("? steht für genau ein Zeichen", "? stands for exactly one character")),
                ] {
                    ui.monospace(code);
                    ui.label(text);
                    ui.end_row();
                }
            });
            if picked {
                ui.close();
            }
        });
        menu.0.on_hover_text(tr("Hilfe, fertige und eigene Masken", "Help, ready-made and own masks"));
        picked
    }

    /// Returns whether one was chosen.
    fn filter_presets(&mut self, ui: &mut Ui) -> bool {
        let mut picked = false;
        ui.menu_button(tr("★ Vorlagen", "★ Presets"), |ui| {
            let mut remove = None;
            for (i, p) in self.s.filter_presets.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button(&p.name).on_hover_text(filter::describe(&p.rules)).clicked() {
                        picked = true;
                        self.s.filters = p.rules.clone();
                        self.s.filter_on = true;
                        ui.close();
                    }
                    if ui.small_button("✖").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                self.s.filter_presets.remove(i);
            }
            ui.separator();
            if ui.button(tr("Diesen Filter merken", "Save this filter")).clicked() {
                let r = &self.s.filters;
                let name = r.iter().filter(|r| !r.field.is_empty()).map(|r| format!("{} {} {}", r.field, r.op, r.value)).collect::<Vec<_>>().join(", ");
                if !name.is_empty() {
                    self.s.filter_presets.push(Preset { name, rules: r.clone() });
                }
            }
        });
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::check::tests::frame;
    use egui::{Event, PointerButton};

    #[test]
    fn a_mask_from_the_menu_shows_only_its_files() {
        let (dir, _) = crate::tags::tests::samples("masked");
        std::fs::rename(dir.join("a.mp3"), dir.join("Lied (Live).mp3")).unwrap();
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        a.s.folder = dir.clone();
        // There is another star on the right.
        a.show_right = false;
        let all = a.rows.len();
        let mut time = 1.0;
        let mut click = |a: &mut App, text: &str| {
            let pos = (0..4).filter_map(|_| frame(&ctx, a, &mut time, Vec::new(), text)).last().unwrap_or_else(|| panic!("{text} is not shown"));
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
                frame(&ctx, a, &mut time, events, "");
            }
            while a.busy() {
                a.receive();
            }
        };
        click(&mut a, "★");
        click(&mut a, "Nur Live-Aufnahmen");
        assert_eq!((a.s.mask.as_str(), a.rows.len()), ("*live*", 1));
        a.s.mask = "gibtesnicht".into();
        click(&mut a, "Maske anwenden (Eingabetaste)");
        assert_eq!((a.rows.len(), a.nothing_fits().is_some()), (0, true));
        a.s.mask = "!live".into();
        click(&mut a, "Maske anwenden (Eingabetaste)");
        assert_eq!(a.rows.len(), all - 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_filter_is_explained_and_applied() {
        let (dir, _) = crate::tags::tests::samples("filtered");
        let (ctx, mut a) = crate::app::tests::app_in(&dir);
        a.s.folder = dir.clone();
        a.show_right = false;
        let all = a.rows.len();
        let mut time = 1.0;
        let mut act = |a: &mut App, text: &str, press: bool| {
            let pos = (0..4).filter_map(|_| frame(&ctx, a, &mut time, Vec::new(), text)).last().unwrap_or_else(|| panic!("{text} is not shown"));
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            for events in [vec![Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]].into_iter().take(if press { 4 } else { 0 }) {
                frame(&ctx, a, &mut time, events, "");
            }
            while a.busy() {
                a.receive();
            }
        };
        let rule = |field: &str, value: &str| Rule { field: field.into(), op: "=".into(), value: value.into(), or: false };
        a.s.filters = vec![rule("%Z%", "mp3")];
        act(&mut a, "Filter ist aus. Eingestellt: Dateityp ist „mp3“", false);
        act(&mut a, "Filter anwenden (Eingabetaste)", true);
        let some = a.rows.len();
        assert!(a.s.filter_on && some > 0 && some < all);
        act(&mut a, "Nur Lieder: Dateityp ist „mp3“", false);
        // Off and on again count at once.
        act(&mut a, "⏷ Filter an", true);
        assert_eq!((a.s.filter_on, a.rows.len()), (false, all));
        act(&mut a, "⏷ Filter an", true);
        assert_eq!(a.rows.len(), some);
        a.s.filters = vec![rule("%Z%", "xyz")];
        act(&mut a, "Filter anwenden (Eingabetaste)", true);
        assert_eq!(a.rows.len(), 0);
        act(&mut a, "Keine Datei in diesem Ordner passt zu: Filter.\nLinks unten lässt sich das ändern oder ausschalten.", false);
        // A mistake is named and changes nothing.
        a.s.filters = vec![rule("Genre", "Rock")];
        act(&mut a, "„Genre“ ist kein Feld. Mit % ein Feld wählen.", false);
        act(&mut a, "Filter anwenden (Eingabetaste)", true);
        assert_eq!(a.filter_used, [rule("%Z%", "xyz")]);
        a.s.filters = vec![rule("%Z%", "mp3")];
        act(&mut a, "?", true);
        act(&mut a, "Lieder ohne Genre", false);
        // The same help appears when the pointer rests on the button.
        let (ctx, mut time) = (egui::Context::default(), 1.0);
        let pos = (0..4).filter_map(|_| frame(&ctx, &mut a, &mut time, Vec::new(), "?")).last().unwrap();
        frame(&ctx, &mut a, &mut time, vec![Event::PointerMoved(pos)], "");
        assert!((0..30).any(|_| frame(&ctx, &mut a, &mut time, Vec::new(), "Lieder ohne Genre").is_some()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
