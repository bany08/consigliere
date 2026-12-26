//! Finding files that are probably the same piece of music.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::fields;
use crate::tags::{extension, FileData};
use crate::text::sounds_like;
use crate::vars::stem;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub names: bool,
    /// Also by sound and by one name containing the other.
    pub names_loose: bool,
    pub tags: bool,
    pub tags_loose: bool,
    /// One title containing the other is enough.
    pub tags_aggressive: bool,
    pub same_album: bool,
    pub same_artist: bool,
    pub checksum: bool,
    pub check_duration: bool,
    pub seconds: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            names: true,
            names_loose: true,
            tags: true,
            tags_loose: true,
            tags_aggressive: true,
            same_album: true,
            same_artist: true,
            checksum: true,
            check_duration: true,
            seconds: 2,
        }
    }
}

struct Item {
    index: usize,
    name: String,
    artist: String,
    title: String,
    album: String,
    ext: String,
    ms: u64,
}

fn contains(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a.contains(b) || b.contains(a))
}

/// Returns groups of positions in `files`. `step` is told the progress and stops
/// the search by returning `false`.
pub fn find(files: &[FileData], o: &Options, mut step: impl FnMut(usize) -> bool) -> Vec<Vec<usize>> {
    let mut items: Vec<Item> = files
        .iter()
        .enumerate()
        .map(|(index, f)| Item {
            index,
            name: stem(&f.path).to_uppercase(),
            artist: f.values[fields::ARTIST].trim().to_uppercase(),
            title: f.values[fields::TITLE].trim().to_uppercase(),
            album: f.values[fields::ALBUM].trim().to_uppercase(),
            ext: extension(&f.path),
            ms: f.audio.ms,
        })
        .collect();
    // Sorted by length, only neighbours within the allowed difference have to be compared.
    items.sort_by_key(|i| (i.ms, i.index));
    let limit = o.seconds as u64 * 1000;
    let mut sums: HashMap<usize, Option<String>> = HashMap::new();
    let mut used = vec![false; items.len()];
    let mut groups = Vec::new();
    for a in 0..items.len() {
        if !step(a) {
            break;
        }
        if used[a] {
            continue;
        }
        let mut group = vec![items[a].index];
        for b in a + 1..items.len() {
            if o.check_duration && items[b].ms - items[a].ms > limit {
                break;
            }
            if !used[b] && same(&items[a], &items[b], o, |i| {
                sums.entry(i).or_insert_with(|| checksum(&files[i].path)).clone()
            }) {
                used[b] = true;
                group.push(items[b].index);
            }
        }
        if group.len() > 1 {
            group.sort();
            groups.push(group);
        }
    }
    groups.sort();
    groups
}

fn checksum(path: &Path) -> Option<String> {
    crate::audio::checksum(path).ok()
}

fn same(a: &Item, b: &Item, o: &Options, mut sum: impl FnMut(usize) -> Option<String>) -> bool {
    if o.names && !a.name.is_empty() {
        if a.name == b.name {
            return true;
        }
        if o.names_loose && (sounds_like(&a.name, &b.name) || contains(&a.name, &b.name)) {
            return true;
        }
    }
    let allowed = (!o.same_album || a.album == b.album) && (!o.same_artist || a.artist == b.artist);
    if o.tags && allowed && !a.title.is_empty() && !b.title.is_empty() && !a.artist.is_empty() {
        let artist = a.artist == b.artist || (o.tags_loose && (sounds_like(&a.artist, &b.artist) || contains(&a.artist, &b.artist)));
        let title = a.title == b.title
            || (o.tags_loose && sounds_like(&a.title, &b.title))
            || (o.tags_aggressive && contains(&a.title, &b.title));
        if artist && title {
            return true;
        }
    }
    if o.checksum && a.ext == b.ext && a.ms == b.ms {
        let first = sum(a.index);
        return first.is_some() && first == sum(b.index);
    }
    false
}

/// In every group the best file stays: highest bitrate, then the largest.
pub fn suggest(files: &[FileData], groups: &[Vec<usize>]) -> Vec<bool> {
    let mut mark = vec![false; files.len()];
    for g in groups {
        let best = g.iter().copied().max_by_key(|&i| (files[i].audio.bitrate, files[i].size, std::cmp::Reverse(i)));
        for &i in g {
            mark[i] = Some(i) != best;
        }
    }
    mark
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, artist: &str, title: &str, ms: u64, bitrate: u32) -> FileData {
        let mut f = crate::vars::tests::sample();
        f.path = format!("/gibt/es/nicht/{name}").into();
        f.values[fields::ARTIST] = artist.into();
        f.values[fields::TITLE] = title.into();
        f.audio.ms = ms;
        f.audio.bitrate = bitrate;
        f
    }

    #[test]
    fn groups_and_suggestion() {
        let files = [
            file("mozart - andante.mp3", "Mozart", "Andante", 411_000, 128),
            file("zz.mp3", "Bach", "Fuge", 411_500, 128),
            file("xq.mp3", "Mozart", "Andante Elvira", 411_900, 160),
            file("mozart - andante lang.mp3", "Mozart", "Andante", 500_000, 320),
        ];
        let g = find(&files, &Options::default(), |_| true);
        assert_eq!(g, [vec![0, 2]]);
        assert_eq!(suggest(&files, &g), [true, false, false, false]);
        let any_length = Options { check_duration: false, ..Default::default() };
        assert_eq!(find(&files, &any_length, |_| true), [vec![0, 2, 3]]);
    }
}
