//! Checks whether artist, title and year of a song can be right. MusicBrainz is asked first,
//! Wikipedia only if the year is in doubt. Genre and film are looked up where they are missing.
//! Nothing is changed; everything found is a proposal.

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::app::{start, App, Msg, Row};
use crate::i18n::tr;
use crate::offers::{self, Extra, Offer, FILM, GENRE};
use crate::online::{self, Appearance, Records};
use crate::settings::Column;
use crate::{clip, fields};

/// Artist, title and year.
pub type Values = [String; 3];

/// What the services know about a song.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Finding {
    pub known: bool,
    /// Better values, where the present ones are in doubt.
    pub proposals: [Option<String>; 3],
    /// Further ones, if the sources do not agree.
    pub others: [Vec<String>; 3],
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
    /// Nothing is wrong, but there is a proposal, such as a missing genre.
    Offer,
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
            State::Offer => tr("Vorschlag", "proposal"),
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
            State::Offer => "fits, with proposals",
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
        let taken = |i: usize| f.proposals[i].as_ref() == Some(&now[i]) || f.others[i].contains(&now[i]);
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

    /// Proposals for each value, the best first. One that was taken settles the others.
    pub fn proposals(&self) -> [Vec<String>; 3] {
        let now = self.check_values();
        match &self.check {
            Some(Check { answer: Ok(f), .. }) if self.check_state() == Some(State::Doubt) => std::array::from_fn(|i| {
                let all: Vec<String> = f.proposals[i].iter().chain(&f.others[i]).cloned().collect();
                if all.contains(&now[i]) { Vec::new() } else { all }
            }),
            _ => Default::default(),
        }
    }

    pub fn take_proposal(&mut self, which: usize, n: usize) {
        let Some(new) = self.proposals()[which].get(n).cloned() else { return };
        match which {
            0 => self.values[fields::ARTIST] = new,
            1 => self.values[fields::TITLE] = new,
            _ => self.take_year(&new),
        }
        self.result = None;
    }

    /// A value typed by hand; after the year come genre, film and album. `false` if it is no year.
    /// The album can be emptied for a song that came out as a single only; the other fields stay.
    pub fn type_value(&mut self, which: usize, text: &str) -> bool {
        let text = text.trim();
        if which > 2 {
            let f = [fields::GENRE, fields::FILM, fields::ALBUM][which - 3];
            if self.values[f] != text {
                self.values[f] = text.into();
                self.result = None;
            }
            return true;
        }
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
        self.drop_offers();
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

/// The answer, and the records of the song under its right name.
pub fn ask(asked: &Values, languages: [&str; 2], go_on: &impl Fn() -> bool) -> online::Result<(Finding, Records)> {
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
    if let Some(y) = better_year(now, records.first, told) {
        f.proposals[2] = Some(y.to_string());
        f.others[2] = told.filter(|t| *t != y).iter().map(u32::to_string).collect();
    }
    Ok((f, records))
}

/// Films the song may have been released for: soundtracks among the records of the first two years.
fn films_of(records: &Records) -> Vec<(String, &Appearance)> {
    let last = records.first.map_or(0, |y| y + 1);
    let mut films: Vec<(String, &Appearance)> = Vec::new();
    for a in &records.list {
        let early = a.year().parse::<u32>().is_ok_and(|y| y <= last) && a.more.iter().any(|m| m == "Soundtrack");
        let Some(f) = Some(a).filter(|_| early).and_then(|a| clip::film_from(&a.title, "Soundtrack")) else { continue };
        if films.len() < 3 && !films.iter().any(|x| online::letters(&x.0) == online::letters(&f)) {
            films.push((f, a));
        }
    }
    films
}

/// What to look for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parts {
    /// Artist, title and year.
    pub names: bool,
    pub genre: bool,
    pub film: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Parts { names: true, genre: true, film: true }
    }
}

/// The questions about one song.
struct Task {
    path: PathBuf,
    asked: Values,
    parts: Parts,
    /// The present values of genre, film and album.
    genre: String,
    film: String,
    album: String,
}

/// What a job has learnt so far. The same question is asked once.
#[derive(Default)]
struct Known {
    songs: HashMap<Values, (Finding, Records)>,
    genres: HashMap<String, Vec<&'static str>>,
}

/// Everything a song got in answer.
#[derive(Default)]
struct Answer {
    check: Option<Box<Check>>,
    extras: Vec<(usize, Extra)>,
    error: Option<String>,
}

impl Row {
    /// What is still to be asked about this song, or everything once more.
    fn task(&self, parts: Parts, again: bool) -> Option<Task> {
        let film = self.values[fields::FILM].trim().is_empty();
        let parts = Parts {
            names: parts.names && (again || self.check_state().is_none_or(State::open)),
            genre: parts.genre && self.genre_missing() && (again || !self.searched(GENRE)),
            film: parts.film && film && (again || !self.searched(FILM)),
        };
        let asked = self.check_values();
        // Without a name only the first question has an answer: that something is missing.
        let blank = asked[0].trim().is_empty() || asked[1].trim().is_empty();
        let parts = if blank { Parts { genre: false, film: false, ..parts } } else { parts };
        let [genre, film, album] = [fields::GENRE, fields::FILM, fields::ALBUM].map(|f| self.values[f].clone());
        (parts.names || parts.genre || parts.film).then(|| Task { path: self.data.path.clone(), asked, parts, genre, film, album })
    }
}

/// `None` if the person has cancelled.
fn work_on(t: &Task, known: &mut Known, languages: [&str; 2], go_on: &impl Fn() -> bool) -> Option<Answer> {
    let mut a = Answer::default();
    let asked = [t.asked[0].clone(), t.asked[1].clone()];
    let mut better = asked.clone();
    let mut records = None;
    if t.parts.names {
        let answer = if t.asked[0].trim().is_empty() || t.asked[1].trim().is_empty() {
            Ok(Finding::default())
        } else if let Some((f, r)) = known.songs.get(&t.asked) {
            records = Some(r.clone());
            Ok(f.clone())
        } else {
            let answer = ask(&t.asked, languages, go_on);
            if !go_on() {
                return None;
            }
            answer.map(|(f, r)| {
                known.songs.insert(t.asked.clone(), (f.clone(), r.clone()));
                records = Some(r);
                f
            })
        };
        match &answer {
            Ok(f) => (0..2).for_each(|i| better[i] = f.proposals[i].clone().unwrap_or_else(|| asked[i].clone())),
            Err(e) => a.error = Some(e.clone()),
        }
        a.check = Some(Box::new(Check { asked: t.asked.clone(), answer, kept: None }));
        if a.error.is_some() {
            // The other questions go to the same service; they stay open.
            return Some(a);
        }
    }
    let extra = |before: &str, offers: Vec<String>, sources: Vec<(String, String)>| Extra {
        asked: asked.clone(),
        better: better.clone(),
        before: before.into(),
        offers: offers.into_iter().map(Offer::Text).collect(),
        sources,
        searched: true,
    };
    let failed = |e: &str, which: usize| Extra { searched: false, ..extra("", Vec::new(), vec![(format!("{}: {e}", offers::name(which)), String::new())]) };
    if t.parts.film {
        let new = if let Some(f) = clip::film_from(&t.album, &t.genre) {
            extra(&t.film, vec![f], vec![(format!("{}: Album „{}“", offers::name(FILM), t.album), String::new())])
        } else {
            let year = t.asked[2].parse().ok().filter(|y| (1880..=2100).contains(y));
            let list = records.map_or_else(|| whole(online::history(&better[0], &better[1], year, go_on)?), Ok);
            if !go_on() {
                return None;
            }
            match &list {
                Ok(r) => {
                    let source = |on: &Appearance| (format!("{}: Soundtrack „{}“ ({})", offers::name(FILM), on.title, on.year()), on.page.clone());
                    let (films, sources) = films_of(r).into_iter().map(|(f, on)| (f, source(on))).unzip();
                    extra(&t.film, films, sources)
                }
                Err(e) => {
                    a.error = Some(e.clone());
                    failed(e, FILM)
                }
            }
        };
        a.extras.push((FILM, new));
    }
    if t.parts.genre && a.error.is_none() {
        let artist = online::main_artist(&better[0]);
        let found = match known.genres.get(&artist) {
            Some(g) => Ok(g.clone()),
            None => online::genres(&artist),
        };
        if !go_on() {
            return None;
        }
        let new = match found {
            Ok(g) => {
                let source = (format!("{}: {} {artist} (MusicBrainz)", offers::name(GENRE), tr("Stil von", "style of")), String::new());
                let e = extra(&t.genre, g.iter().map(|g| g.to_string()).collect(), Some(source).filter(|_| !g.is_empty()).into_iter().collect());
                known.genres.insert(artist, g);
                e
            }
            Err(e) => {
                let x = failed(&e, GENRE);
                a.error = Some(e);
                x
            }
        };
        a.extras.push((GENRE, new));
    }
    Some(a)
}

/// The answer in one line.
fn summary(t: &Task, a: &Answer) -> String {
    if let Some(e) = &a.error {
        return e.clone();
    }
    let mut new = Vec::new();
    let mut parts = Vec::new();
    let or = tr(" oder ", " or ");
    if let Some(c) = &a.check {
        if let Ok(f) = &c.answer {
            let names = [tr("Künstler", "artist"), tr("Titel", "title"), tr("Jahr", "year")];
            for (i, name) in names.iter().enumerate() {
                let all: Vec<String> = f.proposals[i].iter().chain(&f.others[i]).cloned().collect();
                new.extend((!all.is_empty()).then(|| format!("{name} {}", all.join(or))));
            }
        }
        parts.push(c.state(&t.asked).name().to_string());
    }
    for (w, e) in a.extras.iter().filter(|(_, e)| !e.offers.is_empty()) {
        new.push(format!("{} {}", offers::name(*w), e.offers.iter().map(Offer::text).collect::<Vec<_>>().join(or)));
    }
    if !new.is_empty() {
        parts.push(format!("{}: {}", tr("Vorschlag", "proposal"), new.join(", ")));
    }
    if parts.is_empty() { tr("nichts gefunden", "nothing found").into() } else { parts.join(" · ") }
}

impl App {
    /// How many of these songs have open questions.
    pub fn to_check(&self, rows: &[usize], again: bool) -> usize {
        rows.iter().filter(|&&i| self.rows[i].task(self.s.look_for, again).is_some()).count()
    }

    /// Asks for the songs that have open questions, or for all if there are none.
    pub fn check_songs(&mut self, ctx: &egui::Context, paths: &[PathBuf]) {
        if self.busy() {
            return;
        }
        self.finish_edit();
        self.show_checks();
        self.player = None;
        self.trail.clear();
        let parts = self.s.look_for;
        let all: Vec<&Row> = self.rows.iter().filter(|r| paths.contains(&r.data.path)).collect();
        let mut work: Vec<Task> = all.iter().filter_map(|r| r.task(parts, false)).collect();
        if work.is_empty() {
            work = all.iter().filter_map(|r| r.task(parts, true)).collect();
        }
        let languages = if self.s.english { ["en", "de"] } else { ["de", "en"] };
        self.job = Some(start(ctx, tr("Angaben suchen und prüfen", "Finding and checking details"), move |w| {
            let total = work.len();
            let mut known = Known::default();
            let (mut done, mut in_a_row) = (0, 0);
            let mut trouble = None;
            for (n, t) in work.into_iter().enumerate() {
                if !w.step(n, total) {
                    break;
                }
                let file = || t.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let song = if t.asked[1].trim().is_empty() { file() } else { format!("{} – {}", t.asked[0], t.asked[1]) };
                w.send(Msg::Doing(format!("{}/{total}  {song}", n + 1), false));
                let Some(a) = work_on(&t, &mut known, languages, &|| !w.cancelled()) else { break };
                w.send(Msg::Doing(format!("    → {}", summary(&t, &a)), false));
                w.send(Msg::Checked(t.path, a.check, a.extras));
                match a.error {
                    None => (done, in_a_row) = (done + 1, 0),
                    Some(e) => {
                        in_a_row += 1;
                        if in_a_row == 3 {
                            // The service cannot be reached; every further song would fail as well.
                            trouble = Some(e);
                            break;
                        }
                    }
                }
            }
            let mut text = format!("{done} {} {total} {}", tr("von", "of"), tr("Liedern geprüft", "songs checked"));
            if let Some(e) = trouble {
                text = format!("{}: {e} ({text})", tr("Prüfung abgebrochen", "Check stopped"));
            } else if w.cancelled() {
                text = format!("{} ({text})", tr("Abgebrochen", "Cancelled"));
            }
            w.send(Msg::Doing(text.clone(), false));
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
        let finding = Finding { known: true, proposals: [Some("Band".into()), None, Some("1982".into())], ..Default::default() };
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
        let f = Finding { known: true, proposals: [Some("Band".into()), Some("Lied".into()), Some("1982".into())], ..Default::default() };
        r.check = Some(Check { asked: r.check_values(), answer: Ok(f), kept: None });
        (0..3).for_each(|i| r.take_proposal(i, 0));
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
        let f = ask(&asked, ["de", "en"], &|| true).unwrap().0;
        println!("{asked:?} in {:.1} s: {f:?}", t.elapsed().as_secs_f32());
        assert_eq!((f.proposals.each_ref().map(|p| p.as_deref()), f.known), (want, known));
    }

    fn song(values: &[(usize, &str)]) -> Row {
        let mut d = crate::vars::tests::sample();
        for f in [fields::GENRE, fields::FILM, fields::ALBUM, fields::ORIGINAL_YEAR] {
            d.values[f].clear();
        }
        for (f, v) in values {
            d.values[*f] = v.to_string();
        }
        Row::new(d)
    }

    #[test]
    fn only_what_is_missing_is_asked() {
        let mut r = song(&[(fields::ARTIST, "Band"), (fields::TITLE, "Lied"), (fields::YEAR, "1982"), (fields::GENRE, "Pop")]);
        let parts = |r: &Row, p: Parts, again: bool| r.task(p, again).map(|t| (t.parts.names, t.parts.genre, t.parts.film));
        let all = Parts::default();
        assert_eq!(parts(&r, all, false), Some((true, false, true)));
        assert_eq!(parts(&r, Parts { names: false, film: false, ..all }, true), None);
        // Asked and answered, the song is done; without an answer it is not.
        r.check = Some(Check { asked: r.check_values(), answer: Ok(Finding { known: true, ..Default::default() }), kept: None });
        let mut film = Extra { asked: ["Band".into(), "Lied".into()], better: ["Band".into(), "Lied".into()], searched: true, ..Default::default() };
        r.extras[FILM] = Some(film.clone());
        assert_eq!((parts(&r, all, false), parts(&r, all, true)), (None, Some((true, false, true))));
        film.searched = false;
        r.extras[FILM] = Some(film);
        assert_eq!(parts(&r, all, false), Some((false, false, true)));
        assert_eq!(parts(&song(&[(fields::ARTIST, ""), (fields::TITLE, "Lied")]), all, false), Some((true, false, false)));
    }

    #[test]
    fn films_are_recognised_by_album_and_record() {
        let on = |title: &str, date: &str, more: &str| Appearance { title: title.into(), date: date.into(), more: vec![more.into()], ..Default::default() };
        let list = vec![on("Single", "1982", ""), on("Rocky III", "1982-06", "Soundtrack"), on("Später: Original Soundtrack", "1999", "Soundtrack")];
        let r = Records { list, first: Some(1982), partial: false };
        let names = |r: &Records| films_of(r).into_iter().map(|f| f.0).collect::<Vec<_>>();
        assert_eq!(names(&r), ["Rocky III"]);
        assert!(names(&Records { list: r.list[2..].to_vec(), ..r.clone() }).is_empty());
        let two = [on("Rocky III: Original Motion Picture Score", "1982", "Soundtrack"), on("Anderer Film", "1983", "Soundtrack")];
        assert_eq!(names(&Records { list: r.list.iter().chain(&two).cloned().collect(), ..r }), ["Rocky III", "Anderer Film"]);
        // The album is enough, nobody has to be asked.
        let row = song(&[(fields::ARTIST, "Band"), (fields::TITLE, "Lied"), (fields::ALBUM, "Probe (Original Motion Picture Soundtrack)")]);
        let t = row.task(Parts { names: false, genre: false, film: true }, false).unwrap();
        let a = work_on(&t, &mut Known::default(), ["de", "en"], &|| true).unwrap();
        assert_eq!((a.extras[0].0, a.extras[0].1.offers.clone()), (FILM, vec![Offer::Text("Probe".into())]));
        assert!(summary(&t, &a).ends_with("Probe"));
    }

    /// Genre and film are found together with the year, and nothing is overwritten.
    #[test]
    #[ignore]
    fn live_check_everything() {
        let mut r = song(&[(fields::ARTIST, "Survivor"), (fields::TITLE, "Eye of the Tiger"), (fields::YEAR, "2004")]);
        let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let s = said.clone();
        online::tell_with(Some(Box::new(move |l, _| s.borrow_mut().push(l))));
        let t = r.task(Parts::default(), false).unwrap();
        let a = work_on(&t, &mut Known::default(), ["de", "en"], &|| true).unwrap();
        online::tell_with(None);
        println!("{}\n{}\n{:?}", said.borrow().join("\n"), summary(&t, &a), a.extras);
        r.check = a.check.map(|c| *c);
        a.extras.into_iter().for_each(|(w, e)| r.extras[w] = Some(e));
        assert!(!r.tags_changed() && !said.borrow().is_empty());
        (0..3).for_each(|f| r.take_proposal(f, 0));
        [GENRE, FILM].into_iter().for_each(|w| r.take_offer(w, 0));
        assert_eq!((r.year(), r.values[fields::GENRE].as_str(), r.values[fields::FILM].as_str()), ("1982", "Rock", "Rocky III"));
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
