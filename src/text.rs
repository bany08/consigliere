//! Text rules: upper and lower case, splitting by mask, sound comparison,
//! characters that are not allowed in names. The rules are described in MECHANICS.md.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CaseRules {
    pub separators: String,
    pub lower: String,
    pub upper: String,
    /// One replacement per line: `old;new`.
    pub exceptions: String,
    pub upper_after: String,
    pub sentence_ends: String,
}

impl Default for CaseRules {
    fn default() -> Self {
        CaseRules {
            separators: "-.()[]{}:&/,=;".into(),
            lower: "of on is it aka at vs feat the and to my all your you so this in or".into(),
            upper: "UB40 U2 NRG ZZ OMD A1 U96 2XLC ATB EMF I XXX II III IV VI VII V CD CD1 CD2 MC USA UK TLC UFO AC DC DMX ABBA GR".into(),
            exceptions: " a ; A ".into(),
            upper_after: ".-([{,-".into(),
            sentence_ends: ".?;".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Case {
    Upper,
    Lower,
    Proper,
    First,
    Sentence,
}

impl Case {
    pub const ALL: [Case; 5] = [Case::Proper, Case::Upper, Case::Lower, Case::First, Case::Sentence];

    pub fn from_letter(c: char) -> Option<Case> {
        Some(match c.to_ascii_lowercase() {
            'u' => Case::Upper,
            'l' => Case::Lower,
            'p' => Case::Proper,
            'f' => Case::First,
            's' => Case::Sentence,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Case::Upper => tr("ALLES GROSS", "ALL UPPER"),
            Case::Lower => tr("alles klein", "all lower"),
            Case::Proper => tr("Wortanfänge Groß", "Proper Case"),
            Case::First => tr("Erster Buchstabe groß", "First letter upper"),
            Case::Sentence => tr("Satzanfänge groß", "Sentence case"),
        }
    }
}

pub fn change_case(s: &str, case: Case, rules: &CaseRules) -> String {
    match case {
        Case::Upper => s.to_uppercase(),
        Case::Lower => s.to_lowercase(),
        Case::First => first_upper(&s.to_lowercase()),
        Case::Sentence => sentence(&s.to_lowercase(), &rules.sentence_ends),
        Case::Proper => proper(s, rules),
    }
}

/// Raises the first character that is not a space.
fn first_upper(s: &str) -> String {
    match s.char_indices().find(|(_, c)| !c.is_whitespace()) {
        Some((i, c)) => format!("{}{}{}", &s[..i], c.to_uppercase(), &s[i + c.len_utf8()..]),
        None => s.to_string(),
    }
}

fn sentence(s: &str, ends: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut raise = true;
    for c in s.chars() {
        if raise && c.is_alphanumeric() {
            out.extend(c.to_uppercase());
            raise = false;
        } else {
            out.push(c);
            raise |= ends.contains(c);
        }
    }
    out
}

fn proper(s: &str, rules: &CaseRules) -> String {
    let lower = s.to_lowercase();
    let is_break = |c: char| c.is_whitespace() || rules.separators.contains(c) || matches!(c, '"' | '“' | '„');
    let listed = |list: &str, w: &str| list.split_whitespace().any(|x| x.to_lowercase() == w);
    let mut out = String::with_capacity(s.len());
    let mut rest = lower.as_str();
    while let Some(c) = rest.chars().next() {
        if is_break(c) {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let end = rest.find(is_break).unwrap_or(rest.len());
        let word = &rest[..end];
        if listed(&rules.upper, word) {
            out.push_str(&word.to_uppercase());
        } else if listed(&rules.lower, word) && !out.trim_end().ends_with(|c| rules.upper_after.contains(c)) {
            out.push_str(word);
        } else {
            out.push_str(&first_upper(word));
        }
        rest = &rest[end..];
    }
    for line in rules.exceptions.lines() {
        if let Some((old, new)) = line.split_once(';') {
            out = replace_ignore_case(&out, old, new);
        }
    }
    first_upper(&out)
}

pub fn replace_ignore_case(s: &str, old: &str, new: &str) -> String {
    if old.is_empty() {
        return s.to_string();
    }
    let old: Vec<char> = old.chars().collect();
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if i + old.len() <= chars.len() && old.iter().zip(&chars[i..]).all(|(a, b)| same(*a, *b)) {
            out.push_str(new);
            i += old.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

// ------------------------------------------------------------ splitting

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum SplitMode {
    Separators,
    Masks,
    Combined,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitRules {
    pub mode: SplitMode,
    /// One mask per line; `#` stands for a part.
    pub masks: String,
    pub separators: String,
    pub join_repeated: bool,
}

impl Default for SplitRules {
    fn default() -> Self {
        SplitRules { mode: SplitMode::Combined, masks: "# - #\n#.#".into(), separators: "-".into(), join_repeated: true }
    }
}

/// Splits by a mask such as `# - #`; `None` if a separator of the mask is missing.
pub fn split_by_mask(s: &str, mask: &str) -> Option<Vec<String>> {
    let start = mask.find('#')?;
    let mut separators: Vec<&str> = mask[start + 1..].split('#').collect();
    let tail = separators.pop().unwrap_or("");
    let mut rest = s.strip_prefix(&mask[..start]).unwrap_or(s);
    if !tail.is_empty() {
        rest = rest.strip_suffix(tail)?;
    }
    if separators.is_empty() || separators.iter().any(|s| s.is_empty()) {
        return None;
    }
    let mut out = Vec::new();
    for sep in separators {
        let (a, b) = rest.split_once(sep)?;
        out.push(a.to_string());
        rest = b;
    }
    out.push(rest.to_string());
    Some(out)
}

pub fn split(s: &str, rules: &SplitRules) -> Vec<String> {
    if rules.mode != SplitMode::Separators {
        for mask in rules.masks.lines().filter(|m| !m.trim().is_empty()) {
            if let Some(parts) = split_by_mask(s, mask) {
                return parts.into_iter().map(|p| p.trim().to_string()).collect();
            }
        }
        if rules.mode == SplitMode::Masks {
            return vec![s.trim().to_string()];
        }
    }
    s.split(|c| rules.separators.contains(c))
        .map(str::trim)
        .filter(|p| !rules.join_repeated || !p.is_empty())
        .map(str::to_string)
        .collect()
}

// ------------------------------------------------------------ comparing

/// Soundex code of the wanted length.
pub fn soundex(s: &str, len: usize) -> String {
    let value = |c: char| match c {
        'B' | 'F' | 'P' | 'V' => 1,
        'C' | 'G' | 'J' | 'K' | 'Q' | 'S' | 'X' | 'Z' => 2,
        'D' | 'T' => 3,
        'L' => 4,
        'M' | 'N' => 5,
        'R' => 6,
        'H' | 'W' => -1,
        _ => 0,
    };
    let mut chars = s.chars().map(|c| c.to_ascii_uppercase());
    let Some(first) = chars.next() else { return String::new() };
    let mut out = String::from(first);
    let mut last = value(first);
    for c in chars {
        if out.chars().count() >= len {
            break;
        }
        let v = value(c);
        if v > 0 && v != last {
            out.push(char::from(b'0' + v as u8));
        }
        if v >= 0 {
            last = v;
        }
    }
    while out.chars().count() < len {
        out.push('0');
    }
    out
}

/// Whether two texts sound alike, compared at the length of the shorter one.
pub fn sounds_like(a: &str, b: &str) -> bool {
    let n = a.chars().count().min(b.chars().count());
    n > 0 && soundex(a, n) == soundex(b, n)
}

/// `*` and `?` patterns; upper and lower case do not matter.
pub fn wildcard(pattern: &str, s: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let s: Vec<char> = s.to_lowercase().chars().collect();
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < s.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

// ------------------------------------------------------------ names and numbers

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Illegal {
    Remove,
    Space,
    Replace,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct IllegalRules {
    pub how: Illegal,
    pub with: String,
}

impl Default for IllegalRules {
    fn default() -> Self {
        IllegalRules { how: Illegal::Remove, with: "-".into() }
    }
}

pub fn clean_name(s: &str, rules: &IllegalRules) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '/' | '\\' | ':' | '*' | '?' | '<' | '>' | '|' | '"') || c.is_control() {
            match rules.how {
                Illegal::Remove => {}
                Illegal::Space => out.push(' '),
                Illegal::Replace => out.extend(rules.with.chars().filter(|c| !matches!(c, '/' | '\\'))),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PadRules {
    /// Digits minus one; 5 leaves the number as it is.
    pub width: u8,
    /// Keep only the part in front of the slash.
    pub clean: bool,
}

impl Default for PadRules {
    fn default() -> Self {
        PadRules { width: 1, clean: true }
    }
}

pub fn pad_number(s: &str, rules: &PadRules) -> String {
    let one = |p: &str| match p.trim().parse::<u32>() {
        Ok(n) if n > 0 && rules.width < 5 => format!("{n:0w$}", w = rules.width as usize + 1),
        _ => p.to_string(),
    };
    match s.split_once('/') {
        Some((a, _)) if rules.clean => one(a),
        Some((a, b)) => format!("{}/{}", one(a), one(b)),
        None => one(s),
    }
}

pub fn duration(ms: u64) -> String {
    let s = ms / 1000;
    if s > 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// 1234567 → 1.234.567 (or with commas in English).
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push_str(crate::i18n::tr(".", ","));
        }
        out.push(c);
    }
    out
}

/// Days since 1970 to a calendar date (proleptic Gregorian, UTC).
pub fn date_time(t: std::time::SystemTime) -> (String, String) {
    let s = t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let z = (s / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    (format!("{year:04}/{month:02}/{day:02}"), format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60))
}

// ------------------------------------------------------------ workflow

/// One step of the list that is worked through when a template is applied.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Step {
    /// Lines `old;new`.
    Matrix { table: String },
    Case { case: Case },
    /// Removes text in brackets of this kind, for example `()`.
    Parenthesis { pair: String },
    /// Removes `len` characters from position `from` (counted from 1); 0 = to the end.
    Range { from: usize, len: usize },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Task {
    pub active: bool,
    pub step: Step,
    /// Field numbers; empty means all text columns.
    pub fields: Vec<usize>,
}

impl Step {
    pub fn name(&self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Step::Matrix { .. } => tr("Zeichen ersetzen", "Replace characters"),
            Step::Case { .. } => tr("Schreibweise", "Case"),
            Step::Parenthesis { .. } => tr("Klammern entfernen", "Remove parenthesis"),
            Step::Range { .. } => tr("Bereich entfernen", "Remove range"),
        }
    }

    pub fn run(&self, s: &str, rules: &CaseRules) -> String {
        match self {
            Step::Matrix { table } => table
                .lines()
                .filter_map(|l| l.split_once(';'))
                .fold(s.to_string(), |s, (old, new)| if old.is_empty() { s } else { s.replace(old, new) }),
            Step::Case { case } => change_case(s, *case, rules),
            Step::Parenthesis { pair } => {
                let mut it = pair.chars();
                let (Some(open), Some(close)) = (it.next(), it.next()) else { return s.to_string() };
                remove_brackets(s, open, close)
            }
            Step::Range { from, len } => {
                let start = from.saturating_sub(1);
                let end = if *len == 0 { usize::MAX } else { start.saturating_add(*len) };
                s.chars().enumerate().filter(|(i, _)| *i < start || *i >= end).map(|(_, c)| c).collect()
            }
        }
    }
}

fn remove_brackets(s: &str, open: char, close: char) -> String {
    let mut out = s.to_string();
    while let Some(a) = out.find(open) {
        // A bracket that is never closed is left as it is.
        let Some(b) = out[a..].find(close) else { break };
        let before = out[..a].trim_end().to_string();
        let after = out[a + b + close.len_utf8()..].trim_start();
        let gap = if before.is_empty() || after.is_empty() { "" } else { " " };
        out = format!("{before}{gap}{after}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proper_case_follows_the_lists() {
        let r = CaseRules::default();
        let p = |s: &str| change_case(s, Case::Proper, &r);
        assert_eq!(p("the king OF usa"), "The King of USA");
        assert_eq!(p("live (the remix)"), "Live (The Remix)");
        assert_eq!(p("this is a test"), "This is A Test");
        assert_eq!(p("ac/dc - über allem"), "AC/DC - Über Allem");
        assert_eq!(p("don't stop"), "Don't Stop");
        assert_eq!(change_case("HALLO WELT. und du?", Case::Sentence, &r), "Hallo welt. Und du?");
        assert_eq!(change_case(" hALLO", Case::First, &r), " Hallo");
    }

    #[test]
    fn masks_and_separators() {
        let r = SplitRules::default();
        assert_eq!(split("Künstler - Titel-Teil", &r), ["Künstler", "Titel-Teil"]);
        assert_eq!(split("01.Titel", &r), ["01", "Titel"]);
        assert_eq!(split("a--b-c", &r), ["a", "b", "c"]);
        assert_eq!(split_by_mask("(1984) Album", "(#) #").unwrap(), ["1984", "Album"]);
        assert_eq!(split_by_mask("ohne", "# - #"), None);
    }

    #[test]
    fn soundex_known_values() {
        for (s, code) in [("Robert", "R163"), ("Rupert", "R163"), ("Tymczak", "T522"), ("Ashcraft", "A261"), ("Lee", "L000")] {
            assert_eq!(soundex(s, 4), code, "{s}");
        }
        assert!(sounds_like("Meyer", "Meier"));
        assert!(!sounds_like("", "x"));
    }

    #[test]
    fn wildcards() {
        assert!(wildcard("*live*", "Alles LIVE hier"));
        assert!(wildcard("a?c", "abc"));
        assert!(!wildcard("a?c", "ac"));
        assert!(wildcard("*", ""));
    }

    #[test]
    fn numbers() {
        let r = PadRules::default();
        assert_eq!(pad_number("3/12", &r), "03");
        assert_eq!(pad_number("3/12", &PadRules { clean: false, width: 1 }), "03/12");
        assert_eq!(pad_number("A1", &r), "A1");
        assert_eq!(pad_number("3/12", &PadRules { clean: true, width: 2 }), "003");
        assert_eq!(pad_number("3", &PadRules { clean: false, width: 5 }), "3");
        assert_eq!(duration(65_000), "01:05");
        assert_eq!(duration(3_661_000), "1:01:01");
        assert_eq!(thousands(1_234_567), "1.234.567");
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(951_827_696);
        assert_eq!(date_time(t), ("2000/02/29".into(), "12:34:56".into()));
    }

    #[test]
    fn steps() {
        let r = CaseRules::default();
        assert_eq!(Step::Parenthesis { pair: "()".into() }.run("Titel (live) Ende (x)", &r), "Titel Ende");
        assert_eq!(Step::Parenthesis { pair: "()".into() }.run("Titel (live", &r), "Titel (live");
        assert_eq!(Step::Range { from: 1, len: 3 }.run("01 Titel", &r), "Titel");
        assert_eq!(Step::Matrix { table: "_; \nae;ä".into() }.run("Kaefer_Lied", &r), "Käfer Lied");
        assert_eq!(clean_name("AC/DC: Wer?", &IllegalRules::default()), "ACDC Wer");
    }
}
