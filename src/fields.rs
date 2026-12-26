//! The table of metadata fields: their short code, their names on screen and
//! where each file format keeps them. Everything else looks fields up here.

use crate::i18n::tr;

/// Where an ID3v2 tag keeps a field.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Id3 {
    Text(&'static str),
    UserText(&'static str),
    Url(&'static str),
    UserUrl,
    Comment,
    Lyrics,
    People,
}

/// Where an MP4 file keeps a field.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mp4 {
    /// Four-character item holding text.
    Text([u8; 4]),
    /// Number and total, such as track 3 of 12.
    Pair([u8; 4]),
    Genre,
    Tempo,
    Flag([u8; 4]),
    /// Free-form item under `com.apple.iTunes`.
    Free,
}

pub struct Field {
    pub code: &'static str,
    pub de: &'static str,
    pub en: &'static str,
    /// Name in Vorbis comments, also used for free-form MP4 items.
    pub vorbis: &'static str,
    pub ape: &'static str,
    pub id3: Id3,
    pub mp4: Mp4,
    /// Other names that are understood when reading.
    pub also: &'static [&'static str],
}

impl Field {
    pub fn name(&self) -> &'static str {
        tr(self.de, self.en)
    }
}

#[allow(clippy::too_many_arguments)]
const fn f(
    code: &'static str,
    de: &'static str,
    en: &'static str,
    vorbis: &'static str,
    ape: &'static str,
    id3: Id3,
    mp4: Mp4,
    also: &'static [&'static str],
) -> Field {
    Field { code, de, en, vorbis, ape, id3, mp4, also }
}

use Id3::{Comment, Lyrics, People, Text as T, Url as U, UserText as X, UserUrl};
use Mp4::{Flag, Free, Genre, Pair, Tempo, Text as M};

pub const TRACK: usize = 0;
pub const ARTIST: usize = 1;
pub const ALBUM: usize = 2;
pub const TITLE: usize = 3;
pub const YEAR: usize = 4;
pub const GENRE: usize = 5;
pub const COMMENT: usize = 6;
pub const COMPOSER: usize = 7;
pub const LANGUAGE: usize = 8;
pub const RATING: usize = 16;
pub const ALBUM_ARTIST: usize = 20;
pub const PUBLISHER: usize = 22;
pub const DISC: usize = 23;
pub const ORIGINAL_YEAR: usize = 26;
pub const LYRICS: usize = 47;
/// Own addition: the film or series a song belongs to.
pub const FILM: usize = 57;

pub const FIELDS: &[Field] = &[
    f("R", "Track", "Track", "TRACKNUMBER", "Track", T("TRCK"), Pair(*b"trkn"), &["TRACK"]),
    f("A", "Künstler", "Artist", "ARTIST", "Artist", T("TPE1"), M(*b"\xa9ART"), &[]),
    f("L", "Album", "Album", "ALBUM", "Album", T("TALB"), M(*b"\xa9alb"), &[]),
    f("T", "Titel", "Title", "TITLE", "Title", T("TIT2"), M(*b"\xa9nam"), &[]),
    f("Y", "Jahr", "Year", "DATE", "Year", T("TYER"), M(*b"\xa9day"), &["YEAR"]),
    f("G", "Genre", "Genre", "GENRE", "Genre", T("TCON"), Genre, &[]),
    f("C", "Kommentar", "Comment", "COMMENT", "Comment", Comment, M(*b"\xa9cmt"), &["DESCRIPTION"]),
    f("O", "Komponist", "Composer", "COMPOSER", "Composer", T("TCOM"), M(*b"\xa9wrt"), &[]),
    f("N", "Sprache", "Language", "LANGUAGE", "Language", T("TLAN"), Free, &[]),
    f("P", "Copyright", "Copyright", "COPYRIGHT", "Copyright", T("TCOP"), M(*b"cprt"), &[]),
    f("W", "URL", "URL", "URL", "Url", UserUrl, M(*b"\xa9url"), &[]),
    f("E", "Kodiert von", "Encoded by", "ENCODEDBY", "EncodedBy", T("TENC"), M(*b"\xa9too"), &["ENCODED-BY"]),
    f("XT", "Töne", "Tones", "TONES", "Tones", X("TONES"), Free, &[]),
    f("XS", "Stile", "Styles", "STYLES", "Styles", X("STYLES"), Free, &["STYLE"]),
    f("XM", "Stimmung", "Mood", "MOOD", "Mood", X("MOOD"), Free, &[]),
    f("XU", "Situation", "Situation", "SITUATION", "Situation", X("SITUATION"), Free, &["THEME"]),
    f("XR", "Wertung", "Rating", "RATING", "Rating", X("RATING"), Free, &[]),
    f("XQ", "Qualität", "Quality", "QUALITY", "Quality", X("QUALITY"), Free, &[]),
    f("XP", "Tempo", "Tempo", "TEMPO", "Tempo", X("TEMPO"), Free, &[]),
    f("XY", "Typ", "Type", "TYPE", "Type", X("TYPE"), Free, &[]),
    f("AA", "Albumkünstler", "Album artist", "ALBUMARTIST", "AlbumArtist", T("TPE2"), M(*b"aART"), &["ALBUM ARTIST", "BAND"]),
    f("OA", "Originalkünstler", "Original artist", "ORIGARTIST", "OrigArtist", T("TOPE"), Free, &[]),
    f("PU", "Herausgeber", "Publisher", "PUBLISHER", "Publisher", T("TPUB"), Free, &[]),
    f("DI", "Disc", "Disc", "DISCNUMBER", "Discnumber", T("TPOS"), Pair(*b"disk"), &["PARTINSET", "DISC"]),
    f("BP", "BPM", "BPM", "BPM", "BPM", T("TBPM"), Tempo, &[]),
    f("OL", "Originalalbum", "Original album", "ORIGALBUM", "OrigAlbum", T("TOAL"), Free, &[]),
    f("OY", "Originaljahr", "Original year", "ORIGYEAR", "OrigYear", T("TORY"), Free, &[]),
    f("RM", "Remix von", "Remixed by", "MIXARTIST", "MixArtist", T("TPE4"), Free, &["REMIXEDBY"]),
    f("OF", "Originaldateiname", "Original filename", "ORIGFILENAME", "OrigFilename", T("TOFN"), Free, &[]),
    f("CG", "Inhaltsgruppe", "Content group", "CONTENTGROUP", "ContentGroup", T("TIT1"), Free, &[]),
    f("CP", "Compilation", "Compilation", "COMPILATION", "Compilation", T("TCMP"), Flag(*b"cpil"), &[]),
    f("SU", "Untertitel", "Subtitle", "SUBTITLE", "Subtitle", T("TIT3"), Free, &[]),
    f("CO", "Dirigent", "Conductor", "CONDUCTOR", "Conductor", T("TPE3"), Free, &[]),
    f("MT", "Medium", "Media type", "MEDIATYPE", "MediaType", T("TMED"), Free, &[]),
    f("ES", "Encoder-Einstellungen", "Encoder settings", "ENCODERSETTINGS", "EncoderSettings", T("TSSE"), Free, &[]),
    f("IS", "ISRC", "ISRC", "ISRC", "ISRC", T("TSRC"), Free, &[]),
    f("FO", "Dateibesitzer", "File owner", "FILEOWNER", "FileOwner", T("TOWN"), Free, &[]),
    f("NN", "Radiosender", "Radio station", "NETRADIOSTATION", "NetRadioStation", T("TRSN"), Free, &[]),
    f("NO", "Senderbetreiber", "Station owner", "NETRADIOOWNER", "NetRadioOwner", T("TRSO"), Free, &[]),
    f("K", "Tonart", "Initial key", "INITIALKEY", "InitialKey", T("TKEY"), Free, &[]),
    f("SA", "Künstler (Sortierung)", "Sort artist", "ARTISTSORT", "ArtistSort", T("TSOP"), M(*b"soar"), &[]),
    f("SL", "Album (Sortierung)", "Sort album", "ALBUMSORT", "AlbumSort", T("TSOA"), M(*b"soal"), &[]),
    f("ST", "Titel (Sortierung)", "Sort title", "TITLESORT", "TitleSort", T("TSOT"), M(*b"sonm"), &[]),
    f("SR", "Albumkünstler (Sortierung)", "Sort album artist", "ALBUMARTISTSORT", "AlbumArtistSort", T("TSO2"), M(*b"soaa"), &[]),
    f("SC", "Komponist (Sortierung)", "Sort composer", "COMPOSERSORT", "ComposerSort", T("TSOC"), M(*b"soco"), &[]),
    f("LW", "Textdichter", "Lyricist", "LYRICIST", "Lyricist", T("TEXT"), Free, &[]),
    f("LO", "Original-Textdichter", "Original lyricist", "ORIGLYRICIST", "OrigLyricist", T("TOLY"), Free, &[]),
    f("LY", "Liedtext", "Lyrics", "LYRICS", "Lyrics", Lyrics, M(*b"\xa9lyr"), &["UNSYNCEDLYRICS"]),
    f("IP", "Beteiligte", "Involved people", "INVOLVEDPEOPLE", "InvolvedPeople", People, Free, &[]),
    f("WC", "Kaufseite", "Commercial page", "WWWCOMMERCIALINFO", "WWWCommercialInfo", U("WCOM"), Free, &[]),
    f("WP", "Copyright-Seite", "Copyright page", "WWWCOPYRIGHT", "WWWCopyright", U("WCOP"), Free, &[]),
    f("WF", "Seite der Datei", "Audio file page", "WWWAUDIOFILE", "WWWAudioFile", U("WOAF"), Free, &[]),
    f("WA", "Seite des Künstlers", "Artist page", "WWWARTIST", "WWWArtist", U("WOAR"), Free, &[]),
    f("WS", "Seite der Quelle", "Audio source page", "WWWAUDIOSOURCE", "WWWAudioSource", U("WOAS"), Free, &[]),
    f("WN", "Seite des Senders", "Radio station page", "WWWRADIOPAGE", "WWWRadioPage", U("WORS"), Free, &[]),
    f("WM", "Bezahlseite", "Payment page", "WWWPAYMENT", "WWWPayment", U("WPAY"), Free, &[]),
    f("WU", "Seite des Herausgebers", "Publisher page", "WWWPUBLISHER", "WWWPublisher", U("WPUB"), Free, &[]),
    f("FI", "Film/Serie", "Film/series", "FILM", "Film", X("FILM"), Free, &["MOVIE"]),
];

pub fn count() -> usize {
    FIELDS.len()
}

pub fn by_code(code: &str) -> Option<usize> {
    FIELDS.iter().position(|f| f.code.eq_ignore_ascii_case(code))
}

/// Field for a Vorbis, APE or free-form MP4 name; upper and lower case do not matter.
pub fn by_key(key: &str) -> Option<usize> {
    FIELDS
        .iter()
        .position(|f| f.vorbis.eq_ignore_ascii_case(key) || f.ape.eq_ignore_ascii_case(key))
        .or_else(|| FIELDS.iter().position(|f| f.also.iter().any(|a| a.eq_ignore_ascii_case(key))))
}

/// The fields of the editor tab "People and addresses".
pub fn is_people_or_url(i: usize) -> bool {
    FIELDS[i].code == "IP" || matches!(FIELDS[i].id3, Id3::Url(_))
}

/// The fields of the editor tab "Sorting".
pub fn is_sorting(i: usize) -> bool {
    matches!(FIELDS[i].code, "SA" | "SL" | "ST" | "SR" | "SC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_positions_match_the_table() {
        for (i, code) in [
            (TRACK, "R"), (ARTIST, "A"), (ALBUM, "L"), (TITLE, "T"), (YEAR, "Y"), (GENRE, "G"),
            (COMMENT, "C"), (COMPOSER, "O"), (LANGUAGE, "N"), (RATING, "XR"), (ALBUM_ARTIST, "AA"),
            (PUBLISHER, "PU"), (DISC, "DI"), (LYRICS, "LY"),
            (ORIGINAL_YEAR, "OY"), (FILM, "FI"),
        ] {
            assert_eq!(FIELDS[i].code, code);
        }
    }

    #[test]
    fn codes_are_unique() {
        for (i, a) in FIELDS.iter().enumerate() {
            assert!(FIELDS.iter().skip(i + 1).all(|b| a.code != b.code), "{}", a.code);
        }
    }

    #[test]
    fn alternative_names_are_found() {
        assert_eq!(by_key("album artist"), Some(ALBUM_ARTIST));
        assert_eq!(by_key("Band"), Some(ALBUM_ARTIST));
        assert_eq!(by_key("PartInSet"), Some(DISC));
    }
}
