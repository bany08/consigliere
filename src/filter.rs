//! Filter rows: field, comparison, value, and how the next row is joined.

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::text;
use crate::vars::{self, Source};

pub const OPERATORS: [&str; 14] = ["=", "!=", ">=", "<=", ">", "<", "?", "!?", "~", "!~", "$", "!$", "&", "!&"];

pub fn operator_help(op: &str) -> &'static str {
    match op {
        "=" => tr("gleich", "equal"),
        "!=" => tr("ungleich", "not equal"),
        ">=" => tr("größer oder gleich", "greater or equal"),
        "<=" => tr("kleiner oder gleich", "less or equal"),
        ">" => tr("größer", "greater"),
        "<" => tr("kleiner", "less"),
        "?" => tr("passt zum Muster (* und ?)", "matches pattern (* and ?)"),
        "!?" => tr("passt nicht zum Muster", "does not match pattern"),
        "~" => tr("klingt ähnlich", "sounds like"),
        "!~" => tr("klingt nicht ähnlich", "does not sound like"),
        "$" => tr("Feld kommt im Wert vor", "field is part of value"),
        "!$" => tr("Feld kommt im Wert nicht vor", "field is not part of value"),
        "&" => tr("regulärer Ausdruck", "regular expression"),
        _ => tr("kein Treffer des Ausdrucks", "expression does not match"),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub field: String,
    pub op: String,
    pub value: String,
    /// Joins the next row: `true` = or, `false` = and.
    pub or: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Rule { field: String::new(), op: "=".into(), value: String::new(), or: false }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub rules: Vec<Rule>,
}

fn rule(field: &str, op: &str, value: &str, or: bool) -> Rule {
    Rule { field: field.into(), op: op.into(), value: value.into(), or }
}

pub fn presets() -> Vec<Preset> {
    let p = |name: &str, rules: Vec<Rule>| Preset { name: name.into(), rules };
    vec![
        p("Hat Bilder", vec![rule("%PT%", ">=", "1", false)]),
        p("Hat Liedtext", vec![rule("%LR%", "=", "1", false)]),
        p("Suche in mehreren Feldern", vec![rule("%A%%T%%L%%C%", "?", "*text*", false)]),
        // "None of the tags" has to count tags a file type cannot have as missing, too.
        p("Ohne Tags", (1..=6).filter(|n| *n != 2).map(|n| rule(&format!("%TE{n}%"), "!=", "1", false)).collect()),
        p("Hat ID3", vec![rule("%TE1%%TE3%", "!=", "00", false), rule("%Z%", "=", "mp3", false)]),
    ]
}

/// Examples for the help, each with what it is for.
pub fn examples() -> [(&'static str, Rule); 6] {
    [
        (tr("Lieder ohne Genre", "Songs without a genre"), rule("%G%", "=", "", false)),
        (tr("Titel enthält „love“", "Title contains \"love\""), rule("%T%", "?", "*love*", false)),
        (tr("Lieder der 80er", "Songs of the 80s"), rule("%Y%", "?", "198*", false)),
        (tr("Lieder ab 1980", "Songs from 1980 on"), rule("%Y%", ">=", "1980", false)),
        (tr("Lieder ohne Bild", "Songs without a picture"), rule("%PT%", "=", "0", false)),
        (tr("Bitrate unter 192", "Bitrate below 192"), rule("%B%", "<", "192", false)),
    ]
}

/// Rows without a field do not count.
pub fn in_use(rules: &[Rule]) -> Vec<Rule> {
    rules.iter().filter(|r| !r.field.trim().is_empty()).cloned().collect()
}

/// The codes between the percent signs, if there is nothing else.
fn codes(field: &str) -> Option<Vec<&str>> {
    let inner = field.trim().strip_prefix('%')?.strip_suffix('%')?;
    Some(inner.split("%%").collect())
}

fn field_words(field: &str) -> String {
    let list = vars::list();
    let name = |code: &str| match code.strip_prefix('$') {
        Some(own) => Some(own.to_string()),
        None => list.iter().find(|(c, _)| c[1..c.len() - 1].eq_ignore_ascii_case(code)).map(|(_, n)| n.split(" (").next().unwrap_or(n).to_string()),
    };
    codes(field).and_then(|c| c.into_iter().map(name).collect::<Option<Vec<_>>>()).map_or(field.trim().to_string(), |n| n.join(" + "))
}

/// One row in words.
fn row_words(r: &Rule) -> String {
    let (f, v) = (field_words(&r.field), r.value.as_str());
    let flag = codes(&r.field).is_some_and(|c| c.len() == 1 && (c[0].eq_ignore_ascii_case("LR") || c[0].to_uppercase().starts_with("TE")));
    let quoted = |words: &str| format!("{f} {words} „{v}“");
    let pattern = |not: bool| {
        let core = v.trim_matches('*');
        let (words, core) = match (v.starts_with('*'), v.ends_with('*')) {
            _ if v.is_empty() => return format!("{f} {}", if not { tr("ist ausgefüllt", "is filled in") } else { tr("ist leer", "is empty") }),
            _ if core.is_empty() || core.contains(['*', '?']) => ([tr("passt zu", "fits"), tr("passt nicht zu", "does not fit")], v),
            (true, true) => ([tr("enthält", "contains"), tr("enthält nicht", "does not contain")], core),
            (false, true) => ([tr("beginnt mit", "begins with"), tr("beginnt nicht mit", "does not begin with")], core),
            (true, false) => ([tr("endet mit", "ends with"), tr("endet nicht mit", "does not end with")], core),
            (false, false) => ([tr("ist", "is"), tr("ist nicht", "is not")], core),
        };
        format!("{f} {} „{core}“", words[usize::from(not)])
    };
    match r.op.as_str() {
        "=" | "!=" if v.is_empty() => pattern(r.op == "!="),
        "=" | "!=" if flag && v == "1" => format!("{f}: {}", if r.op == "=" { tr("ja", "yes") } else { tr("nein", "no") }),
        "=" => quoted(tr("ist", "is")),
        "!=" => quoted(tr("ist nicht", "is not")),
        ">=" => quoted(tr("ist mindestens", "is at least")),
        "<=" => quoted(tr("ist höchstens", "is at most")),
        ">" => quoted(tr("ist größer als", "is greater than")),
        "<" => quoted(tr("ist kleiner als", "is less than")),
        "?" => pattern(false),
        "!?" => pattern(true),
        "~" => quoted(tr("klingt wie", "sounds like")),
        "!~" => quoted(tr("klingt nicht wie", "does not sound like")),
        "$" => format!("{f} {} „{v}“{}", tr("kommt in", "is part of"), tr(" vor", "")),
        "!$" => format!("{f} {} „{v}“{}", tr("kommt nicht in", "is not part of"), tr(" vor", "")),
        "&" => quoted(tr("passt zum Ausdruck", "fits the expression")),
        _ => quoted(tr("passt nicht zum Ausdruck", "does not fit the expression")),
    }
}

/// What the filter shows, in words. Empty if it shows everything.
pub fn describe(rules: &[Rule]) -> String {
    let rules = in_use(rules);
    let mut out = String::new();
    for (i, r) in rules.iter().enumerate() {
        out += &row_words(r);
        if i + 1 < rules.len() {
            // "And" binds stronger, the comma shows it.
            out += if r.or { tr(", oder ", ", or ") } else { tr(" und ", " and ") };
        }
    }
    out
}

/// A row that cannot do what was meant.
pub fn problem(rules: &[Rule]) -> Option<String> {
    let known = |code: &str| {
        let mut c = code.chars();
        let first = c.next();
        first.is_some_and(|f| "#?*!$".contains(f))
            || (first.is_some_and(|f| "FDUfdu".contains(f)) && c.as_str().parse::<u8>().is_ok())
            || vars::list().iter().any(|(k, _)| k[1..k.len() - 1].eq_ignore_ascii_case(code))
    };
    for r in rules {
        let field = r.field.trim();
        if field.is_empty() {
            if !r.value.trim().is_empty() {
                return Some(tr("In einer Zeile fehlt das Feld, sie zählt nicht. Mit % ein Feld wählen.", "One row has no field and does not count. Choose one with %.").into());
            }
        } else if !field.split('%').skip(1).step_by(2).any(known) {
            return Some(format!("„{field}“ {}", tr("ist kein Feld. Mit % ein Feld wählen.", "is not a field. Choose one with %.")));
        }
    }
    Filter::new(rules).err().map(|_| tr("Der reguläre Ausdruck ist fehlerhaft.", "The regular expression is not valid.").into())
}

/// A filter ready to use. Expressions are translated only once.
pub struct Filter {
    rules: Vec<(Rule, Option<regex::Regex>)>,
}

impl Filter {
    pub fn new(rules: &[Rule]) -> Result<Self, String> {
        let mut out = Vec::new();
        for r in rules.iter().filter(|r| !r.field.trim().is_empty()) {
            let regex = match r.op.as_str() {
                "&" | "!&" => Some(regex::Regex::new(&r.value).map_err(|e| e.to_string())?),
                _ => None,
            };
            out.push((r.clone(), regex));
        }
        Ok(Filter { rules: out })
    }

    pub fn matches(&self, src: &Source) -> bool {
        if self.rules.is_empty() {
            return true;
        }
        let mut group = true;
        for (i, (r, regex)) in self.rules.iter().enumerate() {
            group = group && test(r, regex.as_ref(), src);
            if r.or || i + 1 == self.rules.len() {
                if group {
                    return true;
                }
                group = true;
            }
        }
        false
    }
}

fn test(r: &Rule, regex: Option<&regex::Regex>, src: &Source) -> bool {
    let field = vars::expand(&r.field, src, None);
    let value = r.value.as_str();
    let order = || {
        let number = |s: &str| s.trim().replace(crate::i18n::tr(".", ","), "").parse::<f64>().ok();
        match (number(&field), number(value)) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            _ => field.as_str().cmp(value),
        }
    };
    match r.op.as_str() {
        "=" => field == value,
        "!=" => field != value,
        ">=" => order().is_ge(),
        "<=" => order().is_le(),
        ">" => order().is_gt(),
        "<" => order().is_lt(),
        "?" => text::wildcard(value, &field),
        "!?" => !text::wildcard(value, &field),
        "~" => alike(&field, value),
        "!~" => !alike(&field, value),
        "$" => value.contains(&field),
        "!$" => !value.contains(&field),
        "&" => regex.is_some_and(|x| x.is_match(&field)),
        "!&" => regex.is_some_and(|x| !x.is_match(&field)),
        _ => false,
    }
}

fn alike(field: &str, value: &str) -> bool {
    let start: String = field.chars().take(value.chars().count()).collect();
    text::soundex(&start, 4) == text::soundex(value, 4)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{CaseRules, SplitRules};

    fn run(rules: &[Rule]) -> bool {
        let d = crate::vars::tests::sample();
        let (split, case) = (SplitRules::default(), CaseRules::default());
        let src = Source { data: &d, values: &d.values, user: &d.user, counter: "", split: &split, case: &case };
        Filter::new(rules).unwrap().matches(&src)
    }

    #[test]
    fn single_rules() {
        assert!(run(&[rule("%A%", "=", "AC/DC", false)]));
        assert!(!run(&[rule("%A%", "=", "ac/dc", false)]));
        assert!(run(&[rule("%B%", ">", "99", false)]));
        assert!(run(&[rule("%T%", "?", "*bells*", false)]));
        assert!(run(&[rule("%T%", "~", "Hels Bels", false)]));
        assert!(run(&[rule("%Z%", "$", "mp3;ogg", false)]));
        assert!(run(&[rule("%T%", "&", "^H.*s$", false)]));
        assert!(run(&[]));
    }

    #[test]
    fn and_binds_stronger_than_or() {
        let yes = |or| rule("%Z%", "=", "mp3", or);
        let no = |or| rule("%Z%", "=", "ogg", or);
        assert!(run(&[no(false), yes(true), yes(false)]));
        assert!(!run(&[yes(false), no(true), no(false)]));
        assert!(run(&[yes(true), no(false), no(false)]));
    }

    #[test]
    fn filters_are_put_into_words() {
        let say = |f: &str, op: &str, v: &str| describe(&[rule(f, op, v, false)]);
        for (f, op, v, want) in [
            ("%G%", "=", "", "Genre ist leer"),
            ("%G%", "!=", "", "Genre ist ausgefüllt"),
            ("%t%", "?", "*love*", "Titel enthält „love“"),
            ("%T%", "!?", "love*", "Titel beginnt nicht mit „love“"),
            ("%T%", "?", "love", "Titel ist „love“"),
            ("%T%", "?", "l?ve*", "Titel passt zu „l?ve*“"),
            ("%Y%", ">=", "1980", "Jahr ist mindestens „1980“"),
            ("%LR%", "=", "1", "Liedtext vorhanden: ja"),
            ("%TE1%", "!=", "1", "ID3v1 vorhanden: nein"),
            ("%A%%T%", "?", "*x*", "Künstler + Titel enthält „x“"),
            ("%$Regal%", "=", "B3", "Regal ist „B3“"),
            ("%*A,1,1%", "=", "A", "1 Zeichen des Künstlers ab Stelle 1 ist „A“"),
            ("%Z%", "$", "mp3;ogg", "Dateityp kommt in „mp3;ogg“ vor"),
            ("", "=", "x", ""),
        ] {
            assert_eq!(say(f, op, v), want);
        }
        let three = [rule("%G%", "=", "", false), rule("%Y%", ">", "1980", true), rule("%A%", "=", "ABBA", false)];
        assert_eq!(describe(&three), "Genre ist leer und Jahr ist größer als „1980“, oder Künstler ist „ABBA“");
    }

    #[test]
    fn mistakes_are_noticed() {
        let wrong = |f: &str, op: &str, v: &str| problem(&[rule(f, op, v, false)]).is_some();
        assert!(wrong("Genre", "=", "Rock") && wrong("%nix%", "=", "") && wrong("", "=", "Rock") && wrong("%T%", "&", "(") && wrong("%", "=", ""));
        assert!(!wrong("", "=", "") && !wrong("%G%", "=", "") && !wrong("%F2%", "=", "x") && !wrong("%A% - %T%", "=", "x"));
        assert!(presets().iter().all(|p| problem(&p.rules).is_none()));
        assert!(vars::list().iter().all(|(c, _)| !wrong(c, "=", "")));
    }

    #[test]
    fn the_examples_do_what_they_say() {
        let hits: Vec<bool> = examples().iter().map(|(_, r)| run(std::slice::from_ref(r))).collect();
        // The sample has neither genre nor year, but a picture and 192 kbit/s.
        assert_eq!(hits, [true, false, false, false, false, false]);
        let mut d = crate::vars::tests::sample();
        for (f, v) in [(crate::fields::GENRE, "Rock"), (crate::fields::TITLE, "Big Love"), (crate::fields::YEAR, "1987-04-13")] {
            d.values[f] = v.into();
        }
        (d.pictures, d.audio.bitrate) = (0, 128);
        let (split, case) = (SplitRules::default(), CaseRules::default());
        let src = Source { data: &d, values: &d.values, user: &d.user, counter: "", split: &split, case: &case };
        let hits: Vec<bool> = examples().iter().map(|(_, r)| Filter::new(std::slice::from_ref(r)).unwrap().matches(&src)).collect();
        assert_eq!(hits, [false, true, true, true, true, true]);
    }

    #[test]
    fn presets_work() {
        let hits: Vec<bool> = presets().iter().map(|p| run(&p.rules)).collect();
        assert_eq!(hits, [true, false, false, false, true]);
    }
}
