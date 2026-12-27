//! Checks whether artist, title and year of a song can be right. MusicBrainz is asked first,
//! Wikipedia only if the year is in doubt. Nothing is changed; doubts come with a proposal.

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui;

use crate::app::{start, App, Msg, Row};
use crate::fields;
use crate::i18n::tr;
use crate::online::{self, Records};
use crate::settings::Column;

/// Artist, title and year.
pub type Values = [String; 3];

/// What the services know about a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finding {
    pub known: bool,
    /// Better values, where the present ones are in doubt.
    pub proposals: [Option<String>; 3],
    /// Text and address.
    pub sources: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct Check {
    /// The values at the time of the question.
    pub asked: Values,
    pub answer: Result<Finding, String>,
    /// Values the person has declared right.
    pub kept: Option<Values>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Fits,
    Doubt,
    Unknown,
    /// No answer from the service.
    Failed,
    /// Changed by hand since the question.
    Changed,
    Incomplete,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Fits => tr("passt", "fits"),
            State::Doubt => tr("zweifelhaft", "doubtful"),
            State::Unknown => tr("nicht gefunden", "not found"),
            State::Failed => tr("keine Antwort", "no answer"),
            State::Changed => tr("neu prüfen", "check again"),
            State::Incomplete => tr("unvollständig", "incomplete"),
        }
    }

    /// The word Claude is told.
    pub fn key(self) -> &'static str {
        match self {
            State::Fits => "fits",
            State::Doubt => "doubtful",
            State::Unknown => "not found",
            State::Failed => "no answer",
            State::Changed => "changed since the check",
            State::Incomplete => "incomplete",
        }
    }

    /// Asking (again) can bring something new.
    pub fn open(self) -> bool {
        matches!(self, State::Failed | State::Changed)
    }
}

impl Check {
    pub fn state(&self, now: &Values) -> State {
        let blank = now[0].trim().is_empty() || now[1].trim().is_empty();
        let or_blank = |s| if blank { State::Incomplete } else { s };
        if self.kept.as_ref() == Some(now) {
            return or_blank(State::Fits);
        }
        let Ok(f) = &self.answer else {
            return or_blank(if self.asked == *now { State::Failed } else { State::Changed });
        };
        let taken = |i: usize| f.proposals[i].as_ref() == Some(&now[i]);
        if (0..3).any(|i| now[i] != self.asked[i] && !taken(i)) {
            or_blank(State::Changed)
        } else if (0..3).any(|i| f.proposals[i].is_some() && !taken(i)) {
            // Also where a name is missing: the proposal may fill it.
            State::Doubt
        } else {
            or_blank(if f.known { State::Fits } else { State::Unknown })
        }
    }
}

impl Row {
    pub fn check_values(&self) -> Values {
        [self.values[fields::ARTIST].clone(), self.values[fields::TITLE].clone(), self.year().to_string()]
    }

    pub fn check_state(&self) -> Option<State> {
        Some(self.check.as_ref()?.state(&self.check_values()))
    }

    /// Proposals that are not taken over yet.
    pub fn proposals(&self) -> [Option<String>; 3] {
        let now = self.check_values();
        match &self.check {
            Some(Check { answer: Ok(f), .. }) if self.check_state() == Some(State::Doubt) => std::array::from_fn(|i| f.proposals[i].clone().filter(|p| *p != now[i])),
            _ => Default::default(),
        }
    }

    pub fn take_proposal(&mut self, which: usize) {
        let Some(new) = self.proposals()[which].take() else { return };
        match which {
            0 => self.values[fields::ARTIST] = new,
            1 => self.values[fields::TITLE] = new,
            _ => self.take_year(&new),
        }
        self.result = None;
    }

    /// A value typed by hand. `false` if it is no year.
    pub fn type_value(&mut self, which: usize, text: &str) -> bool {
        let text = text.trim();
        if self.check_values()[which] == text {
            return true;
        }
        match which {
            0 => self.values[fields::ARTIST] = text.into(),
            1 => self.values[fields::TITLE] = text.into(),
            _ if text.is_empty() => {
                let f = self.year_field();
                self.values[f].clear();
            }
            _ if text.len() == 4 && crate::clip::year(text).is_some() => self.take_year(text),
            _ => return false,
        }
        self.result = None;
        true
    }

    pub fn declare_right(&mut self) {
        let now = self.check_values();
        if let Some(c) = &mut self.check {
            c.kept = Some(now);
        }
    }
}

/// A year is good enough if one of the two sources has it. Otherwise MusicBrainz counts, because
/// the year from the article is only the first one in its text.
fn better_year(now: Option<u32>, records: Option<u32>, article: Option<u32>) -> Option<u32> {
    if now.is_some() && (now == records || now == article) {
        return None;
    }
    records.or(article)
}

/// Puts the better name in place of the old one; additions such as "(Live)" or "feat. B" stay.
fn better_name(whole: &str, part: &str, new: &str) -> Option<String> {
    if online::letters(part) == online::letters(new) {
        return None;
    }
    Some(if !part.is_empty() && whole.contains(part) { whole.replacen(part, new, 1) } else { new.to_string() })
}

/// Half an answer would raise false doubts.
fn whole(r: Records) -> online::Result<Records> {
    if r.partial {
        return Err(tr("Der Dienst ist gerade überlastet. Bitte später noch einmal versuchen.", "The service is busy. Please try again later.").into());
    }
    Ok(r)
}

pub fn ask(asked: &Values, languages: [&str; 2], go_on: &impl Fn() -> bool) -> online::Result<Finding> {
    let [artist, title, year] = asked;
    let now: Option<u32> = year.parse().ok().filter(|y| (1880..=2100).contains(y));
    let mut f = Finding::default();
    let mut names = (artist.clone(), title.clone());
    let mut records = whole(online::history(artist, title, now, go_on)?)?;
    if records.list.is_empty() && go_on() {
        let turned = whole(online::history(title, artist, None, go_on)?)?;
        if !turned.list.is_empty() {
            names = (title.clone(), artist.clone());
            f.proposals = [Some(title.clone()), Some(artist.clone()), None];
            records = turned;
        } else if let Some(near) = online::similar(artist, title)?.filter(|_| go_on()) {
            f.proposals = [better_name(artist, &online::main_artist(artist), &near.0), better_name(title, &online::plain_title(title), &near.1), None];
            records = whole(online::history(&near.0, &near.1, now, go_on)?)?;
            f.known = true;
            names = near;
        }
    }
    f.known |= !records.list.is_empty();
    if let Some(first) = records.first {
        let of_that_year = || records.list.iter().filter(|a| a.year() == first.to_string());
        let a = of_that_year().find(|a| !a.is_sampler()).or_else(|| of_that_year().next());
        if let Some(a) = a {
            f.sources.push((format!("MusicBrainz: {first}, „{}“ ({})", a.title, a.kind()), a.page.clone()));
        }
    }
    let mut told = None;
    if now.is_none() || now != records.first {
        for l in languages {
            if !go_on() {
                break;
            }
            let Some(a) = online::article(&names.0, &names.1, l)? else { continue };
            f.known = true;
            told = a.year();
            let y = told.map(|y| format!("{y}, ")).unwrap_or_default();
            f.sources.push((format!("Wikipedia: {y}„{}“", a.title), a.url));
            if told.is_some() {
                break;
            }
        }
    }
    f.proposals[2] = better_year(now, records.first, told).map(|y| y.to_string());
    Ok(f)
}

impl App {
    /// Asks for the songs that have no valid answer yet, or for all if every song has one.
    pub fn check_songs(&mut self, ctx: &egui::Context, paths: &[PathBuf]) {
        if self.busy() {
            return;
        }
        self.finish_edit();
        self.show_checks();
        let all: Vec<&Row> = self.rows.iter().filter(|r| paths.contains(&r.data.path)).collect();
        let open = |r: &&Row| r.check_state().is_none_or(State::open);
        let some = all.iter().any(open);
        let work: Vec<(PathBuf, Values)> = all.into_iter().filter(|r| !some || open(r)).map(|r| (r.data.path.clone(), r.check_values())).collect();
        let languages = if self.s.english { ["en", "de"] } else { ["de", "en"] };
        self.job = Some(start(ctx, tr("Angaben prüfen", "Checking details"), move |w| {
            let total = work.len();
            let mut known: HashMap<Values, Finding> = HashMap::new();
            let (mut done, mut in_a_row) = (0, 0);
            let mut trouble = None;
            for (n, (path, asked)) in work.into_iter().enumerate() {
                if !w.step(n, total) {
                    break;
                }
                let answer = if asked[0].trim().is_empty() || asked[1].trim().is_empty() {
                    Ok(Finding::default())
                } else if let Some(f) = known.get(&asked) {
                    Ok(f.clone())
                } else {
                    let answer = ask(&asked, languages, &|| !w.cancelled());
                    if w.cancelled() {
                        break;
                    }
                    in_a_row = if answer.is_err() { in_a_row + 1 } else { 0 };
                    if let Ok(f) = &answer {
                        known.insert(asked.clone(), f.clone());
                    }
                    answer
                };
                done += usize::from(answer.is_ok());
                let error = answer.as_ref().err().cloned();
                w.send(Msg::Checked(path, Box::new(Check { asked, answer, kept: None })));
                if in_a_row == 3 {
                    // The service cannot be reached; every further song would fail as well.
                    trouble = error;
                    break;
                }
            }
            let mut text = format!("{done} {} {total} {}", tr("von", "of"), tr("Liedern geprüft", "songs checked"));
            if let Some(e) = trouble {
                text = format!("{}: {e} ({text})", tr("Prüfung abgebrochen", "Check stopped"));
            }
            w.send(Msg::Status(text));
        }));
    }

    /// Adds the column with the verdicts to the list, next to the result.
    pub fn show_checks(&mut self) {
        if self.s.columns.contains(&Column::Check) {
            return;
        }
        let at = self.s.columns.iter().position(|c| *c == Column::Result).map_or(self.s.columns.len(), |n| n + 1);
        self.s.columns.insert(at, Column::Check);
        self.cursor.1 += usize::from(self.cursor.1 >= at);
        self.sort = self.sort.map(|(c, up)| (c + usize::from(c >= at), up));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &str, t: &str, y: &str) -> Values {
        [a.into(), t.into(), y.into()]
    }

    #[test]
    fn one_source_is_enough_for_a_year() {
        for (now, records, article, want) in [
            (Some(1982), Some(1982), None, None),
            (Some(1985), Some(1984), Some(1985), None),
            (Some(2004), Some(1982), Some(1982), Some(1982)),
            (Some(2004), Some(1982), Some(1973), Some(1982)),
            (Some(2004), None, Some(1982), Some(1982)),
            (None, Some(1982), None, Some(1982)),
            (Some(2004), None, None, None),
            (None, None, None, None),
        ] {
            assert_eq!(better_year(now, records, article), want, "{now:?} {records:?} {article:?}");
        }
    }

    #[test]
    fn additions_to_names_stay() {
        assert_eq!(better_name("Qeen feat. B", "Qeen", "Queen"), Some("Queen feat. B".into()));
        assert_eq!(better_name("Rapsody (Live)", "Rapsody (Live)", "Rhapsody"), Some("Rhapsody".into()));
        assert_eq!(better_name("ACDC", "ACDC", "AC/DC"), None);
        assert_eq!(better_name("Celine", "Celine", "Céline"), Some("Céline".into()));
    }

    #[test]
    fn the_verdict_follows_the_values() {
        let finding = Finding { known: true, proposals: [Some("Band".into()), None, Some("1982".into())], sources: Vec::new() };
        let mut c = Check { asked: v("Bnd", "Lied", "2004"), answer: Ok(finding), kept: None };
        assert_eq!(c.state(&v("Bnd", "Lied", "2004")), State::Doubt);
        // Taken one after the other.
        assert_eq!(c.state(&v("Band", "Lied", "2004")), State::Doubt);
        assert_eq!(c.state(&v("Band", "Lied", "1982")), State::Fits);
        assert_eq!(c.state(&v("Band", "Lied", "1983")), State::Changed);
        assert_eq!(c.state(&v("Bnd", "Anders", "2004")), State::Changed);
        assert_eq!(c.state(&v("Bnd", " ", "2004")), State::Incomplete);
        c.kept = Some(v("Bnd", "Lied", "2004"));
        assert_eq!(c.state(&v("Bnd", "Lied", "2004")), State::Fits);
        assert_eq!(c.state(&v("Bnd", "Lied", "2005")), State::Changed);
        c = Check { asked: v("A", "B", ""), answer: Err("x".into()), kept: None };
        assert_eq!((c.state(&v("A", "B", "")), c.state(&v("A", "C", ""))), (State::Failed, State::Changed));
        c.answer = Ok(Finding::default());
        assert_eq!(c.state(&v("A", "B", "")), State::Unknown);
    }

    #[test]
    fn proposals_reach_the_row() {
        let mut d = crate::vars::tests::sample();
        for (f, x) in [(fields::ARTIST, "Lied"), (fields::TITLE, "Band"), (fields::YEAR, "2004"), (fields::ORIGINAL_YEAR, "")] {
            d.values[f] = x.into();
        }
        let mut r = Row::new(d);
        assert_eq!(r.check_state(), None);
        let f = Finding { known: true, proposals: [Some("Band".into()), Some("Lied".into()), Some("1982".into())], sources: Vec::new() };
        r.check = Some(Check { asked: r.check_values(), answer: Ok(f), kept: None });
        (0..3).for_each(|i| r.take_proposal(i));
        assert_eq!(r.check_values(), v("Band", "Lied", "1982"));
        // The year of the record stays.
        assert_eq!([&r.values[fields::YEAR], &r.values[fields::ORIGINAL_YEAR]], ["2004", "1982"]);
        assert_eq!((r.check_state(), r.proposals()), (Some(State::Fits), Default::default()));
        r.values[fields::TITLE] = "Neu".into();
        assert_eq!(r.check_state(), Some(State::Changed));
        r.declare_right();
        assert_eq!(r.check_state(), Some(State::Fits));
        // Typed by hand.
        assert!(r.type_value(0, " Andere ") && r.type_value(2, "1983") && !r.type_value(2, "83") && !r.type_value(2, "1983/84"));
        assert_eq!((r.check_values(), r.check_state()), (v("Andere", "Neu", "1983"), Some(State::Changed)));
        assert_eq!(r.values[fields::YEAR], "2004");
    }

    fn live(asked: Values, want: [Option<&str>; 3], known: bool) {
        let t = std::time::Instant::now();
        let f = ask(&asked, ["de", "en"], &|| true).unwrap();
        println!("{asked:?} in {:.1} s: {f:?}", t.elapsed().as_secs_f32());
        assert_eq!((f.proposals.each_ref().map(|p| p.as_deref()), f.known), (want, known));
    }

    /// These ask the real servers. Run with `cargo test live -- --ignored`.
    #[test]
    #[ignore]
    fn live_check_right() {
        live(v("Toto", "Africa", "1982"), [None, None, None], true);
    }

    #[test]
    #[ignore]
    fn live_check_sampler_year() {
        live(v("Survivor", "Eye of the Tiger", "2004"), [None, None, Some("1982")], true);
    }

    #[test]
    #[ignore]
    fn live_check_swapped() {
        live(v("Dancing Queen", "ABBA", "1976"), [Some("ABBA"), Some("Dancing Queen"), None], true);
    }

    #[test]
    #[ignore]
    fn live_check_misspelt() {
        live(v("Qeen", "Bohemain Rapsody", "1975"), [Some("Queen"), Some("Bohemian Rhapsody"), None], true);
    }

    #[test]
    #[ignore]
    fn live_check_unknown() {
        live(v("Gibtesnichtband", "Gibtesnichtlied", "1999"), [None, None, None], false);
    }
}
