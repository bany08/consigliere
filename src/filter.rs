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
    fn presets_work() {
        let hits: Vec<bool> = presets().iter().map(|p| run(&p.rules)).collect();
        assert_eq!(hits, [true, false, false, false, true]);
    }
}
