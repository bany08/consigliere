//! Which files to show, by their names: `*live*; *mix*; !*remix*`.
//!
//! Entries are separated by `;`. One of them must fit, and none of those with `!` in front.
//! A plain word stands for "contains it". The extension may be left out.

use crate::i18n::tr;
use crate::text::wildcard;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Contains,
    Begins,
    Ends,
    Without,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Contains, Kind::Begins, Kind::Ends, Kind::Without];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Contains => tr("enthält", "contains"),
            Kind::Begins => tr("beginnt mit", "begins with"),
            Kind::Ends => tr("endet mit", "ends with"),
            Kind::Without => tr("ohne", "without"),
        }
    }
}

fn entries(mask: &str) -> impl Iterator<Item = &str> {
    mask.split(';').map(str::trim).filter(|m| !m.trim_start_matches('!').trim().is_empty())
}

/// Entries that must fit, and those that must not, without their `!`.
fn parts(mask: &str) -> (Vec<&str>, Vec<&str>) {
    let (no, yes): (Vec<&str>, Vec<&str>) = entries(mask).partition(|m| m.starts_with('!'));
    (yes, no.into_iter().map(|m| m.trim_start_matches('!').trim()).collect())
}

fn is_plain(entry: &str) -> bool {
    !entry.contains(['*', '?'])
}

fn fits(entry: &str, name: &str) -> bool {
    if is_plain(entry) {
        return name.to_lowercase().contains(&entry.to_lowercase());
    }
    let short = name.rsplit_once('.').map_or(name, |n| n.0);
    wildcard(entry, name) || wildcard(entry, short)
}

pub fn matches(mask: &str, name: &str) -> bool {
    let (yes, no) = parts(mask);
    (yes.is_empty() || yes.iter().any(|m| fits(m, name))) && !no.iter().any(|m| fits(m, name))
}

/// The entry for a word, to be added to a mask.
pub fn entry(kind: Kind, word: &str) -> String {
    let word = word.replace(';', " ");
    let word = word.trim().trim_start_matches('!').trim();
    match kind {
        _ if word.is_empty() => String::new(),
        Kind::Contains => format!("*{word}*"),
        Kind::Begins => format!("{word}*"),
        Kind::Ends => format!("*{word}"),
        Kind::Without => format!("!*{word}*"),
    }
}

/// Adds an entry, unless it is there already.
pub fn add(mask: &mut String, new: &str) {
    if new.is_empty() || entries(mask).any(|m| m == new) {
        return;
    }
    let mut all: Vec<&str> = entries(mask).collect();
    all.push(new);
    *mask = all.join("; ");
}

/// What a mask shows, in words. Empty if it shows everything.
pub fn describe(mask: &str) -> String {
    let words = |m: &str| -> (Option<Kind>, String) {
        let core = m.trim_matches('*');
        if !is_plain(core) || core.is_empty() {
            return (None, m.to_string());
        }
        let kind = match (m.starts_with('*'), m.ends_with('*')) {
            (true, true) => Kind::Contains,
            (false, false) => Kind::Contains,
            (false, true) => Kind::Begins,
            (true, false) => Kind::Ends,
        };
        (Some(kind), core.to_string())
    };
    let (yes, no) = parts(mask);
    let yes: Vec<String> = yes
        .into_iter()
        .map(|m| match words(m) {
            (Some(k), w) => format!("{} „{w}“", k.name()),
            (None, w) => format!("{} „{w}“", tr("passt zu", "fits")),
        })
        .collect();
    let no: Vec<String> = no
        .into_iter()
        .map(|m| match words(m) {
            (Some(Kind::Begins), w) => format!("„{w}“ {}", tr("am Anfang", "at the beginning")),
            (Some(Kind::Ends), w) => format!("„{w}“ {}", tr("am Ende", "at the end")),
            (_, w) => format!("„{w}“"),
        })
        .collect();
    let mut out = String::new();
    if !yes.is_empty() {
        out = format!("{} {}", tr("Name", "Name"), yes.join(tr(" oder ", " or ")));
    }
    if !no.is_empty() {
        out += &format!("{}{} {}", if out.is_empty() { tr("Alle Namen", "All names") } else { "," }, tr(" ohne", " without"), no.join(tr(" und ohne ", " and without ")));
    }
    out
}

/// Ready-made masks with their names.
pub fn examples() -> [(&'static str, &'static str); 5] {
    [
        (tr("Nur Live-Aufnahmen", "Only live recordings"), "*live*"),
        (tr("Keine Live-Aufnahmen", "No live recordings"), "!*live*"),
        (tr("Nur Mixe und Remixe", "Only mixes and remixes"), "*mix*"),
        (tr("Keine Mixe und Remixe", "No mixes and remixes"), "!*mix*"),
        (tr("Nur Namen wie „Künstler - Titel“", "Only names such as \"Artist - Title\""), "* - *"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_chosen() {
        for (mask, name, want) in [
            ("", "a.mp3", true),
            (" ; ! ;", "a.mp3", true),
            ("*live*;*mix*", "Lied (Remix).mp3", true),
            ("*live*;*mix*", "Lied.mp3", false),
            // A plain word is enough, and the extension does not matter.
            ("LIVE", "Lied (Live).mp3", true),
            ("*(live)", "Lied (Live).mp3", true),
            ("*.flac", "Lied.mp3", false),
            ("01*", "01 Lied.mp3", true),
            ("?? *", "01 Lied.mp3", true),
            ("!live", "Lied (Live).mp3", false),
            ("! *live*", "Lied.mp3", true),
            ("*mix*; !*remix*", "Lied (Remix).mp3", false),
            ("*mix*; !*remix*", "Lied (Radio Mix).mp3", true),
        ] {
            assert_eq!(matches(mask, name), want, "{mask} {name}");
        }
    }

    #[test]
    fn masks_are_put_together_and_explained() {
        let mut m = String::new();
        for (k, w) in [(Kind::Contains, "live"), (Kind::Begins, " 01 "), (Kind::Ends, "Ende"), (Kind::Without, "re;mix"), (Kind::Contains, "live"), (Kind::Contains, " ; ")] {
            add(&mut m, &entry(k, w));
        }
        assert_eq!(m, "*live*; 01*; *Ende; !*re mix*");
        assert_eq!(describe(&m), "Name enthält „live“ oder beginnt mit „01“ oder endet mit „Ende“, ohne „re mix“");
        assert_eq!(describe("!live;!a*"), "Alle Namen ohne „live“ und ohne „a“ am Anfang");
        assert_eq!(describe("?? - *"), "Name passt zu „?? - *“");
        assert_eq!(describe(" ;"), "");
    }
}
