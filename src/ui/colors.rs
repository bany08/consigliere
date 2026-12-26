//! All colours of the window, each for the light and the dark look.

use std::cell::Cell;

use eframe::egui::{self, Color32, Theme, ThemePreference};

use crate::settings::Look;

thread_local! {
    /// The window is drawn by a single thread.
    static DARK: Cell<bool> = const { Cell::new(false) };
}

/// Switches the window to the wanted look; called before every frame.
pub fn apply(ctx: &egui::Context, look: Look) {
    ctx.set_theme(match look {
        Look::Light => ThemePreference::Light,
        Look::Dark => ThemePreference::Dark,
        Look::System => ThemePreference::System,
    });
    DARK.set(ctx.theme() == Theme::Dark);
}

pub fn is_dark() -> bool {
    DARK.get()
}

fn pick(light: u32, dark: u32) -> Color32 {
    let c = if is_dark() { dark } else { light };
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub fn good() -> Color32 {
    pick(0x2e6b28, 0x8fd084)
}

pub fn bad() -> Color32 {
    pick(0xb0261e, 0xff8a80)
}

pub fn link() -> Color32 {
    pick(0x103c8c, 0x8db8f5)
}

/// Text that differs from what is in the file.
pub fn changed() -> Color32 {
    pick(0x103cb0, 0x9cc4ff)
}

pub fn text() -> Color32 {
    pick(0x1c1c1c, 0xe2e2e2)
}

/// Hints and values that do not count.
pub fn faint() -> Color32 {
    pick(0x808080, 0x9a9a9a)
}

/// Background of lists and trees.
pub fn list() -> Color32 {
    pick(0xffffff, 0x1c1d1f)
}

/// Every second row of the library.
pub fn list_other() -> Color32 {
    pick(0xf1f1f1, 0x26282a)
}

/// Row numbers and the column with check marks.
pub fn margin() -> Color32 {
    pick(0xececec, 0x2a2c2e)
}

pub fn header() -> Color32 {
    pick(0xe4e4e0, 0x36393c)
}

/// Field names and the empty picture frame.
pub fn label() -> Color32 {
    pick(0xe2e2e2, 0x35383b)
}

pub fn outline() -> Color32 {
    pick(0x808080, 0x8a8d90)
}

/// Frame around the current cell.
pub fn cursor() -> Color32 {
    pick(0x303030, 0xe8e8e8)
}

/// Marking colour of a row, mixed with the list background so that the text stays readable.
pub fn tint(rgb: u32) -> Color32 {
    let share = if is_dark() { 0.22 } else { 0.3 };
    let back = list();
    let mix = |shift: u32, back: u8| {
        let c = (rgb >> shift & 0xff) as f32;
        (back as f32 + (c - back as f32) * share) as u8
    };
    Color32::from_rgb(mix(16, back.r()), mix(8, back.g()), mix(0, back.b()))
}

/// Prepares both looks once at the start.
pub fn style(ctx: &egui::Context) {
    let rgb = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    for (theme, mut v, panel, window, input, text, button, line) in [
        (Theme::Light, egui::Visuals::light(), 0xf0f0ee, 0xf6f6f4, 0xffffff, 0x202020, 0xe3e3e0, 0xc4c4c4),
        (Theme::Dark, egui::Visuals::dark(), 0x26282a, 0x2c2e31, 0x17181a, 0xdedede, 0x3b3e42, 0x55595d),
    ] {
        v.panel_fill = rgb(panel);
        v.window_fill = rgb(window);
        v.extreme_bg_color = rgb(input);
        v.selection.bg_fill = rgb(if theme == Theme::Dark { 0x2a6cb8 } else { 0x3388e0 });
        v.selection.stroke.color = Color32::WHITE;
        v.widgets.noninteractive.fg_stroke.color = rgb(text);
        v.widgets.inactive.fg_stroke.color = rgb(text);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
            w.corner_radius = egui::CornerRadius::same(2);
        }
        v.widgets.inactive.weak_bg_fill = rgb(button);
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, rgb(line));
        if theme == Theme::Dark {
            // Check boxes and separators need more contrast than the default gives them.
            v.widgets.inactive.bg_fill = rgb(button);
            v.widgets.noninteractive.bg_stroke.color = rgb(0x484c50);
        }
        ctx.set_visuals_of(theme, v);
    }
    ctx.options_mut(|o| o.fallback_theme = Theme::Light);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(6.0, 2.0);
        s.interaction.selectable_labels = false;
        for (_, f) in s.text_styles.iter_mut() {
            f.size = f.size.min(16.0);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contrast as defined by the WCAG.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (light(a), light(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_is_readable_in_both_looks() {
        for dark in [false, true] {
            DARK.set(dark);
            let rows = [0x46753e, 0x70b5bc, 0x75954a, 0xb3d0a4, 0x527c9e, 0x75a688, 0xbea7a3, 0x83545c, 0x93b9ce].map(tint);
            for back in rows.into_iter().chain([list(), list_other(), margin(), header(), label()]) {
                for front in [text(), good(), bad(), changed()] {
                    let c = contrast(front, back);
                    assert!(c >= 3.5, "dark {dark}: {front:?} on {back:?} only {c}");
                }
                assert!(contrast(text(), back) >= 7.0);
            }
        }
    }
}
