//! Proposals beyond artist, title and year: genre, film, the album of the original and the cover.
//! Like all proposals they change nothing until the person takes them over.

use eframe::egui;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::app::{start, App, Msg, PicChange, Row};
use crate::check::State;
use crate::i18n::tr;
use crate::online::{self, Appearance};
use crate::tags::Pic;
use crate::{cover, fields};

pub const GENRE: usize = 0;
pub const FILM: usize = 1;
pub const ALBUM: usize = 2;
pub const COVER: usize = 3;
pub const COUNT: usize = 4;

pub fn name(which: usize) -> &'static str {
    [tr("Genre", "Genre"), tr("Film/Serie", "Film/series"), "Album", tr("Titelbild", "Cover")][which]
}

/// The record a song comes from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Original {
    pub title: String,
    pub year: String,
    /// Number on the record and how many there are.
    pub track: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Offer {
    Text(String),
    Album(Original),
    /// The song came out as a single only; the album is to be emptied.
    NoAlbum,
    /// Only the link is known at first. The picture is loaded when the person asks for it.
    Cover { link: String, picture: Option<Result<Pic, String>> },
}

impl Offer {
    pub fn text(&self) -> String {
        match self {
            Offer::Text(t) => t.clone(),
            Offer::Album(o) => format!("{} ({})", o.title, o.year),
            Offer::NoAlbum => tr("Album leeren (nur Single)", "Empty album (single only)").into(),
            Offer::Cover { link, .. } => link.clone(),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Extra {
    /// Artist and title at the time of the question, and as they were corrected.
    pub asked: [String; 2],
    pub better: [String; 2],
    /// The value at that time.
    pub before: String,
    /// The best first; empty if nothing was found.
    pub offers: Vec<Offer>,
    /// Text and address.
    pub sources: Vec<(String, String)>,
    /// The services were asked and have answered.
    pub searched: bool,
}

impl Row {
    fn names(&self) -> [&String; 2] {
        [&self.values[fields::ARTIST], &self.values[fields::TITLE]]
    }

    /// Genre, film or album as it is now.
    pub fn present(&self, which: usize) -> &str {
        match which {
            GENRE => &self.values[fields::GENRE],
            FILM => &self.values[fields::FILM],
            ALBUM => &self.values[fields::ALBUM],
            _ => "",
        }
    }

    /// The song is still the one the answer is about.
    fn extra(&self, which: usize) -> Option<&Extra> {
        let now = self.names();
        self.extras[which].as_ref().filter(|e| (0..2).all(|i| *now[i] == e.asked[i] || *now[i] == e.better[i]))
    }

    pub fn searched(&self, which: usize) -> bool {
        self.extra(which).is_some_and(|e| e.searched)
    }

    /// Proposals that wait for a decision, the best first. One that was taken settles the others.
    pub fn offers(&self, which: usize) -> &[Offer] {
        let now = self.present(which);
        let there = |o: &Offer| match o {
            Offer::Text(t) => now == t,
            Offer::Album(o) => now == o.title,
            Offer::NoAlbum => now.trim().is_empty(),
            Offer::Cover { .. } => false,
        };
        self.extra(which).filter(|e| now == e.before && !e.offers.iter().any(there)).map_or(&[], |e| &e.offers)
    }

    /// Adds a proposal in front of those that are still open.
    pub fn add_offer(&mut self, which: usize, offer: Offer, better: [String; 2], source: (String, String)) {
        let open = !self.offers(which).is_empty();
        let searched = self.searched(which);
        let asked = self.names().map(String::clone);
        let before = self.present(which).to_string();
        let old = self.extras[which].take();
        // A name the services have corrected stays known.
        let better = old.as_ref().filter(|_| open && better == asked).map_or(better, |o| o.better.clone());
        let mut e = Extra { asked, better, before, searched, ..old.filter(|_| open || searched).unwrap_or_default() };
        if !open {
            (e.offers, e.sources) = Default::default();
        }
        // It may be there already, a cover perhaps with its picture.
        let same = |o: &Offer| match (o, &offer) {
            (Offer::Cover { link: a, .. }, Offer::Cover { link: b, .. }) => a == b,
            (a, b) => a == b,
        };
        if !e.offers.iter().any(same) {
            e.offers.insert(0, offer);
        }
        if !e.sources.contains(&source) {
            e.sources.insert(0, source);
        }
        self.extras[which] = Some(e);
    }

    pub fn has_offers(&self) -> bool {
        (0..COUNT).any(|w| !self.offers(w).is_empty())
    }

    /// What the window and the list show: a song that fits can still have proposals.
    pub fn verdict(&self) -> Option<State> {
        match self.check_state() {
            None | Some(State::Fits) if self.has_offers() => Some(State::Offer),
            s => s,
        }
    }

    /// Texts and addresses behind the proposals.
    pub fn extra_sources(&self) -> Vec<&(String, String)> {
        let mut out: Vec<&(String, String)> = Vec::new();
        for s in (0..COUNT).filter_map(|w| self.extra(w)).flat_map(|e| &e.sources) {
            if !s.0.is_empty() && !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }

    /// Takes over a proposal. A cover nobody has seen yet is left alone.
    pub fn take_offer(&mut self, which: usize, n: usize) {
        let Some(offer) = self.offers(which).get(n).cloned() else { return };
        match offer {
            Offer::Text(t) => self.values[if which == GENRE { fields::GENRE } else { fields::FILM }] = t,
            Offer::Album(o) => self.take_original(&o),
            // Year and track stay, as they do when it is emptied by hand.
            Offer::NoAlbum => self.values[fields::ALBUM].clear(),
            Offer::Cover { picture: Some(Ok(p)), .. } => {
                self.pics = Some(PicChange::Swap(p));
                self.extras[COVER] = None;
            }
            Offer::Cover { .. } => return,
        }
        self.result = None;
    }

    /// The year for the quiz never gets later by this.
    fn take_original(&mut self, o: &Original) {
        let before = self.year().to_string();
        let artist = online::main_artist(&self.values[fields::ARTIST]);
        self.take_record(&Appearance { title: o.title.clone(), artist, date: o.year.clone(), track: o.track, disc: 1, ..Default::default() });
        if !before.is_empty() && before.as_str() < self.year() {
            self.values[fields::ORIGINAL_YEAR] = before;
        }
    }

    pub fn drop_offers(&mut self) {
        for e in self.extras.iter_mut().flatten() {
            e.offers.clear();
            // Without a proposal its source says nothing.
            e.sources.clear();
        }
    }

    /// Covers that are proposed and not loaded yet.
    pub fn unseen_covers(&self) -> impl Iterator<Item = &str> {
        self.offers(COVER).iter().filter_map(|o| match o {
            Offer::Cover { link, picture: None | Some(Err(_)) } => Some(link.as_str()),
            _ => None,
        })
    }

    /// The first cover that can be seen.
    pub fn seen_cover(&self) -> Option<usize> {
        self.offers(COVER).iter().position(|o| matches!(o, Offer::Cover { picture: Some(Ok(_)), .. }))
    }
}

impl App {
    pub fn loading_covers(&self) -> bool {
        self.net.as_ref().is_some_and(|j| j.title == loading())
    }

    /// Loads proposed covers to look at. This is the only time a link from Claude is opened by the program.
    pub fn load_covers(&mut self, ctx: &egui::Context, rows: &[usize]) {
        let work: Vec<(PathBuf, String)> = rows.iter().map(|&i| &self.rows[i]).flat_map(|r| r.unseen_covers().map(|l| (r.data.path.clone(), l.to_string()))).collect();
        if work.is_empty() || self.loading_covers() {
            return;
        }
        let max = self.s.cover_max;
        self.net = Some(start(ctx, loading(), move |w| {
            for (path, link) in work {
                if w.cancelled() {
                    break;
                }
                let r = online::picture(&link).and_then(|d| cover::prepare(d, max));
                w.send(Msg::Picture(path, link, r));
            }
        }));
    }

    pub fn picture_loaded(&mut self, path: PathBuf, from: &str, new: Result<Pic, String>) {
        let Some(e) = self.rows.iter_mut().find(|r| r.data.path == path).and_then(|r| r.extras[COVER].as_mut()) else { return };
        for o in &mut e.offers {
            match o {
                Offer::Cover { link, picture } if link == from => {
                    *picture = Some(new);
                    return;
                }
                _ => {}
            }
        }
    }
}

fn loading() -> &'static str {
    tr("Titelbilder laden", "Loading covers")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(values: &[(usize, &str)]) -> Row {
        let mut d = crate::vars::tests::sample();
        for f in [fields::GENRE, fields::FILM, fields::ORIGINAL_YEAR, fields::ALBUM_ARTIST, fields::DISC] {
            d.values[f].clear();
        }
        for (f, v) in [(fields::ARTIST, "Band"), (fields::TITLE, "Lied"), (fields::ALBUM, "Hits"), (fields::YEAR, "2004"), (fields::TRACK, "14/40")].iter().chain(values) {
            d.values[*f] = v.to_string();
        }
        Row::new(d)
    }

    fn offer(r: &mut Row, which: usize, offer: Offer) {
        r.add_offer(which, offer, ["Die Band".into(), "Lied".into()], ("x".into(), String::new()));
    }

    #[test]
    fn several_proposals_stand_side_by_side() {
        let mut r = row(&[]);
        r.extras[GENRE] = Some(Extra { asked: ["Band".into(), "Lied".into()], better: ["Band".into(), "Lied".into()], offers: vec![Offer::Text("Pop".into())], searched: true, ..Default::default() });
        for t in ["Rock", "Pop", "Jazz", "Rock"] {
            offer(&mut r, GENRE, Offer::Text(t.into()));
        }
        assert_eq!(r.offers(GENRE).iter().map(Offer::text).collect::<Vec<_>>(), ["Jazz", "Rock", "Pop"]);
        assert!(r.searched(GENRE));
        // Taking one settles the others.
        r.take_offer(GENRE, 2);
        assert_eq!((r.values[fields::GENRE].as_str(), r.has_offers()), ("Pop", false));
        // A later idea does not bring them back.
        offer(&mut r, GENRE, Offer::Text("Soul".into()));
        assert_eq!(r.offers(GENRE), [Offer::Text("Soul".into())]);
    }

    #[test]
    fn nothing_changes_before_it_is_taken_over() {
        let mut r = row(&[(fields::GENRE, "Pop")]);
        offer(&mut r, GENRE, Offer::Text("Rock, 80er".into()));
        assert_eq!((r.verdict(), r.tags_changed()), (Some(State::Offer), false));
        // The corrected artist is the same song, another one is not.
        r.values[fields::ARTIST] = "Die Band".into();
        assert!(r.has_offers());
        r.values[fields::ARTIST] = "Andere".into();
        assert!(!r.has_offers() && !r.searched(GENRE));
        r.values[fields::ARTIST] = "Band".into();
        // What was typed in the meantime counts.
        r.values[fields::GENRE] = "Jazz".into();
        r.take_offer(GENRE, 0);
        assert_eq!(r.values[fields::GENRE], "Jazz");
        r.values[fields::GENRE] = "Pop".into();
        r.take_offer(GENRE, 0);
        assert_eq!((r.values[fields::GENRE].as_str(), r.verdict()), ("Rock, 80er", None));
        r.extras[FILM] = Some(Extra { asked: ["Band".into(), "Lied".into()], better: ["Die Band".into(), "Lied".into()], searched: true, ..Default::default() });
        offer(&mut r, FILM, Offer::Text("Film".into()));
        r.drop_offers();
        r.take_offer(FILM, 0);
        assert_eq!((r.values[fields::FILM].as_str(), r.searched(FILM)), ("", true));
    }

    #[test]
    fn the_album_never_makes_the_year_later() {
        let original = Original { title: "Platte".into(), year: "1983".into(), track: None };
        for (year, first, want) in [("2004", "", ["1983", ""]), ("1982", "", ["1983", "1982"]), ("2004", "1982", ["1983", "1982"]), ("2004", "1999", ["1983", "1983"]), ("", "", ["1983", ""])] {
            let mut r = row(&[(fields::YEAR, year), (fields::ORIGINAL_YEAR, first)]);
            offer(&mut r, ALBUM, Offer::Album(original.clone()));
            r.take_offer(ALBUM, 0);
            assert_eq!([&r.values[fields::YEAR], &r.values[fields::ORIGINAL_YEAR]], want, "{year} {first}");
            // The number belonged to the sampler.
            assert_eq!([&r.values[fields::ALBUM], &r.values[fields::TRACK]], ["Platte", ""]);
            assert!(!r.has_offers());
        }
    }

    #[test]
    fn a_single_loses_only_its_album() {
        let mut r = row(&[(fields::ALBUM_ARTIST, "Verschiedene"), (fields::DISC, "2")]);
        offer(&mut r, ALBUM, Offer::Album(Original { title: "Platte".into(), year: "1983".into(), track: None }));
        offer(&mut r, ALBUM, Offer::NoAlbum);
        assert_eq!(r.offers(ALBUM).iter().map(Offer::text).collect::<Vec<_>>(), ["Album leeren (nur Single)", "Platte (1983)"]);
        let mut want = r.values.clone();
        want[fields::ALBUM].clear();
        r.take_offer(ALBUM, 0);
        assert_eq!((&r.values, r.has_offers()), (&want, false));
        // Nothing to empty, nothing to propose.
        offer(&mut r, ALBUM, Offer::NoAlbum);
        assert!(!r.has_offers());
        // Dropped, the sampler stays.
        let mut r = row(&[]);
        offer(&mut r, ALBUM, Offer::NoAlbum);
        r.declare_right();
        assert_eq!((r.has_offers(), r.values[fields::ALBUM].as_str()), (false, "Hits"));
    }

    #[test]
    fn a_cover_is_seen_before_it_is_taken() {
        let mut r = row(&[]);
        offer(&mut r, COVER, Offer::Cover { link: "https://x/y.jpg".into(), picture: None });
        r.take_offer(COVER, 0);
        assert!(r.pics.is_none() && r.unseen_covers().count() == 1);
        let pic = cover::prepare(cover::tests::png(50, 50), 1000).unwrap();
        offer(&mut r, COVER, Offer::Cover { link: "https://x/z.jpg".into(), picture: Some(Ok(pic)) });
        assert_eq!((r.seen_cover(), r.unseen_covers().count()), (Some(0), 1));
        r.take_offer(COVER, 0);
        assert!(matches!(&r.pics, Some(PicChange::Swap(p)) if p.kind == cover::FRONT) && !r.has_offers());
    }
}
