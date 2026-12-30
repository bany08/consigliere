# Consigliere

Ein Verwaltungsprogramm für die eigene Musiksammlung: Angaben in den Dateien pflegen, Dateien
umbenennen, Ordner aufräumen, Doppelte finden und kurze Ausschnitte für ein Musik-Ratespiel erstellen.
Die Oberfläche gibt es auf Deutsch und Englisch, hell und dunkel.

![Ausschnitte erstellen](docs/ausschnitte.png)

## Was es kann

| Bereich | Wofür |
|---|---|
| ✏ **Bearbeiten** | Titel, Künstler, Album, Jahr, Genre, Bilder, Liedtexte und viele weitere Felder ändern, einzeln oder für viele Dateien auf einmal. Vorlagen füllen Felder aus dem Dateinamen und umgekehrt. |
| 🗁 **Ordner umbauen** | Dateien nach einem eigenen Muster in Ordner kopieren, verschieben oder verknüpfen, mit Vorschau. |
| 🗐 **Doppelte finden** | Vergleicht Dateinamen, Künstler und Titel (auch ähnlich klingende) und die Tondaten. |
| 📚 **Bibliothek** | Die ganze Sammlung durchsuchen, Suchen merken, Playlists anlegen. |
| ✂ **Ausschnitte** | Kurze Stücke aus Liedern schneiden, mit allen Angaben und einer Liste dazu. |

Dazu kommen die Suche nach Albumdaten und Titelbildern im Internet, das Umwandeln nach MP3, Ogg Vorbis,
Musepack und WAV sowie Listen als CSV und HTML.

![Bearbeiten im dunklen Fenster](docs/bearbeiten-dunkel.png)

## Formate

MP3, AAC, MP4/M4A, FLAC, Ogg Vorbis, Opus, Speex, Monkey's Audio (APE), Musepack (MPC), OptimFROG (OFR),
WavPack und TTA.

## So werden Tags gespeichert

| Format | Tags |
|---|---|
| MP3, AAC | ID3v2.3 (UTF-16), auf Wunsch ID3v2.4 (UTF-8). ID3v1, ID3v2.2 und APEv2 werden gelesen, aber nicht neu angelegt. |
| FLAC, Ogg Vorbis, Opus, Speex | Vorbis Comments |
| MP4, M4A | MP4-Atome |
| APE, MPC, OFR, WavPack, TTA | APEv2 |

- **Alte Tags in MP3 und AAC:** Vorhandene ID3v1- und APEv2-Tags bleiben auf demselben Stand wie ID3v2. Auf Wunsch
  werden sie beim Speichern entfernt; Angaben, die nur dort stehen, und ReplayGain-Werte kommen vorher in ID3v2.
- **Widersprüche:** Bei MP3 und AAC zählt zuerst ID3v2, dann APEv2, dann ID3v1. Unter **Tags bearbeiten → Vergleich**
  stehen alle Tags einer Datei nebeneinander, Abweichungen sind rot. Ein Klick wählt den Wert, der beim Speichern in alle
  vorhandenen Tags kommt.
- **Titelbilder** werden als JPEG (baseline) mit höchstens 1000 × 1000 Bildpunkten eingebettet. Andere Bilder in der
  Datei bleiben erhalten. Auf Wunsch kommt zusätzlich `cover.jpg` in den Ordner, sofern er nur ein Album enthält.
- **Unbekannte Einträge** anderer Programme bleiben erhalten.

Einstellen lässt sich das unter **Datei → Einstellungen → Tags**.

## Installieren

Fertige Pakete für Linux, Windows und macOS stehen unter
[Releases](https://github.com/bany08/consigliere/releases). Für Linux Mint und Ubuntu gibt es ein Installationspaket
(`.deb`): herunterladen, doppelt anklicken, installieren, danach steht Consigliere im Menü. Entfernen lässt es sich wie
jedes andere Programm.

Neue Fassungen kommen danach über die normale Aktualisierungsverwaltung oder mit:

```sh
sudo apt update && sudo apt upgrade
```

Dafür trägt das Paket bei der Installation eine signierte Paketquelle ein (`/etc/apt/sources.list.d/consigliere.sources`).
Wer das nicht möchte, löscht die Datei oder schaltet die Quelle in den Paketquellen des Systems ab; dabei bleibt
es auch nach Aktualisierungen. Beim Entfernen des Programms verschwindet sie mit.

Die übrigen Pakete werden entpackt und direkt gestartet. Das Programm ist nicht signiert, deshalb
warnen Windows und macOS beim ersten Start; was dann zu tun ist, steht beim Download.

### Hilfsprogramme

Einige Funktionen nutzen Hilfsprogramme, die extra installiert werden. Fehlt eines, sagt das Programm Bescheid; alles
andere geht trotzdem.

| Hilfsprogramm | Wofür |
|---|---|
| `ffmpeg` | Ausschnitte erstellen, Umwandeln |
| `ffplay` (gehört zu FFmpeg) | Ausschnitte anhören |
| `lame` | MP3 erzeugen |
| `oggenc` | Ogg Vorbis erzeugen |
| `mpcenc` | Musepack erzeugen |

### Selbst bauen

Nötig ist [Rust](https://rustup.rs) ab Version 1.95.

```sh
git clone https://github.com/bany08/consigliere.git
cd consigliere
cargo build --release
./target/release/consigliere
```

Ein Ordner lässt sich gleich mitgeben: `./target/release/consigliere ~/Musik`

## Nur bestimmte Dateien zeigen

Links unten begrenzt die **Dateimaske** die Liste auf bestimmte Dateinamen. Darunter steht in Worten, was sie bewirkt. Mit
der Eingabetaste wird sie angewendet, ✖ zeigt wieder alles.

| Maske | Bedeutung |
|---|---|
| `live` | Der Name enthält „live“, egal ob groß oder klein. |
| `live; mix` | Das eine oder das andere. |
| `!live` | Nur Namen ohne „live“. |
| `01*` | Der Name beginnt mit 01. `*` steht für beliebigen Text, `?` für genau ein Zeichen. |

Der Knopf ★ daneben setzt eine Maske aus Wörtern zusammen, bietet fertige an und merkt sich eigene. Die Maske gilt auch für
**Ordner umbauen** und **Doppelte finden**.

### Nach dem Inhalt der Tags filtern

Die Auswahl **Alle Musikdateien** links unten beschränkt die Liste auf einen Dateityp. Der **Filter** darunter sieht in die Tags:
Jede Zeile besteht aus Feld (über den Knopf `%`), Vergleich und Wert. Darunter steht in Worten, was dabei herauskommt.
**Filter anwenden** oder die Eingabetaste liest den Ordner damit neu ein.

| Ziel | Feld | Vergleich | Wert |
|---|---|---|---|
| Lieder ohne Genre | `%G%` | `=` | leer lassen |
| Titel enthält „love“ | `%T%` | `?` | `*love*` |
| Lieder der 80er | `%Y%` | `?` | `198*` |
| Lieder ab 1980 | `%Y%` | `>=` | `1980` |
| Lieder ohne Bild | `%PT%` | `=` | `0` |
| Bitrate unter 192 | `%B%` | `<` | `192` |

Dieselben Beispiele zeigt der Knopf **?**. Mehrere Zeilen verknüpft „und“ oder „oder“, dabei gehört „und“ enger zusammen. Bei `=`
muss alles genau stimmen, bei `?` ist Groß- und Kleinschreibung egal. Unter **★ Vorlagen** gibt es fertige Filter, und eigene
lassen sich merken. Der Filter gilt auch für **Ordner umbauen**.

## Ausschnitte für ein Musik-Ratespiel

1. Links den Ordner mit der Musik anklicken und oben **✂ Ausschnitte** wählen.
2. Die gewünschten Lieder ankreuzen, oder **Alle ankreuzen**. Für einen ganzen Bereich das erste Häkchen setzen und das
   letzte mit gedrückter Umschalttaste anklicken; genauso lassen sich Häkchen wieder entfernen.
3. **🌐 Angaben suchen und prüfen** schlägt das Jahr der ersten Veröffentlichung, fehlende Genres und Filme vor.
   Titel und Künstler müssen dafür ausgefüllt sein. Übernommen wird nur, was man anklickt, siehe unten.
4. Mit ▶ in den Ausschnitt hineinhören und bei Bedarf Beginn und Länge ändern.
5. Rechts Zielordner, Länge und Format wählen, dann **Ausschnitte erstellen**.

Ein Klick auf eine Spaltenüberschrift sortiert die Liste, ein zweiter dreht die Reihenfolge um; über den Häkchen kommen die
angekreuzten Lieder nach oben. **Bild** und **Infos** zeigen, ob ein Titelbild und eigene Infos da sind: Draufzeigen zeigt sie,
ein Klick öffnet sie zum Ändern, und ein Klick auf die Überschrift holt die Lieder ohne nach oben. In dieser Reihenfolge werden die Ausschnitte auch nummeriert.

Bei einzelnen Liedern hilft 🔎 weiter, siehe unten. **Aktualisieren** gibt es auch hier: Es schreibt geänderte Angaben in die
Musikdateien, **Rückgängig** nimmt das wieder zurück.

Ein **Rechtsklick** auf ein Lied öffnet ein Menü. Auf Künstler, Jahr, Film/Serie oder Genre überträgt es den Wert auf alle
angekreuzten Lieder, auf Wunsch nur dorthin, wo er fehlt, und es ändert die Schreibweise. Außerdem spielt es das ganze Lied, zeigt den Ordner,
öffnet alle Tags, verwirft Änderungen oder nimmt das Lied aus der Liste. Unter **🔧 Werkzeuge** stehen **Texte aufräumen**,
**Schreibweise** und **Filme am Album erkennen**.

Vorgegeben sind 20 Sekunden ab 0:30, sanft ein- und ausgeblendet. Die Dateinamen können aus Künstler und
Titel bestehen oder nur aus einer Nummer, die nichts verrät. Die Lieder selbst werden dabei nicht verändert; nur der
Export für ein Online-Quiz speichert darin eine Kennung.

Auf Wunsch entsteht dazu die Tabelle `Kartenliste.csv` (UTF-8, durch Strichpunkte getrennt) mit diesen Spalten:

```text
Nr;Dateiname;Titel;Künstler;Jahr;Film/Serie;Genre
```

Weitere Ausschnitte werden hinten angehängt.

Beginn und Länge jedes Lieds merkt sich das Programm, sobald man sie ändert oder den Ausschnitt erstellt, auch nach dem
Beenden. So entsteht beim nächsten Mal derselbe Ausschnitt, oder ein geänderter. **Eigene Zeiten zurücksetzen** vergisst
sie für die angekreuzten Lieder. Gespeichert wird das in den Einstellungen des Programms, nicht in den Musikdateien. Ein
außerhalb des Programms umbenanntes Lied wird nur wiedererkannt, wenn es eine Kennung für das Online-Quiz hat.

### Export für ein Online-Quiz

Steht rechts unter **Wofür** die Auswahl **Für das Online-Quiz**, entstehen Dateien, die sich in eine Datenbank übernehmen
lassen:

| Datei | Inhalt |
|---|---|
| `<id>.mp3` | der Ausschnitt, ohne Tags |
| `<id>.jpg` | das Titelbild mit höchstens 600 × 600 Bildpunkten, falls die Musikdatei eines hat |
| `songs.csv` | `id;interpret;titel;jahr;kategorien;quelle;film` |
| `infos.csv` | `id;info;quelle`, eine Zeile je Info |

Beide Tabellen sind UTF-8 ohne BOM, durch Strichpunkte getrennt, alle Werte in doppelten Anführungszeichen.

- **Kennung:** Die `id` hat 16 zufällige Zeichen aus 0-9 und a-f und beginnt mit einem Buchstaben. Beim ersten Export wird
  sie im Feld `QUIZ_ID` der Musikdatei gespeichert und danach nicht mehr geändert; **Rückgängig** nimmt sie nicht zurück.
  Verloren geht sie, wenn alle Tags entfernt werden.
- **Doppelte Kennungen:** Eine kopierte Musikdatei bringt ihre Kennung mit. Sind beide angekreuzt, wird keine von beiden
  exportiert, sondern beide gemeldet. Ist die Kopie in Wirklichkeit ein anderes Lied, dort das Feld `QUIZ_ID` löschen.
- **Noch einmal exportiert,** ersetzt ein Lied seine Dateien und seine Zeilen in beiden Tabellen. Von Hand eingetragene
  Kategorien bleiben, solange das Feld „Genre“ leer ist. Fallen Infos weg, kommt die alte `infos.csv` in den Papierkorb.
- **Kategorien** kommen aus dem Feld „Genre“, mehrere durch Komma getrennt. `quelle` ist in `songs.csv` der Name der
  Musikdatei, in `infos.csv` ein Link.
- **Film oder Serie** steht in der letzten Spalte und kommt aus dem Feld „Film/Serie“; sie ist leer, wenn das Feld leer ist.
  Eine ältere `songs.csv` ohne diese Spalte wird beim nächsten Export in denselben Ordner ergänzt. Gefüllt wird sie für die
  Lieder, die dabei angekreuzt sind.
- **Eigene Infos** werden bei **Zum Lied nachschlagen** eingetippt (höchstens 1000 Zeichen). Mit **Aktualisieren** kommen
  sie auch in die Musikdatei (`QUIZ_INFO_1`, `QUIZ_INFO_1_QUELLE` und so weiter).
- Lieder ohne Titel, Künstler oder Jahr werden nicht exportiert, sondern gemeldet.

### Zum Lied nachschlagen

Stammt eine Datei von einem Sampler, stehen darin oft Jahr und Album des Samplers. Das Fenster **Zum Lied nachschlagen**
zeigt, was es über das Lied selbst gibt. Es öffnet sich mit 🔎 neben dem Lied, mit einem Rechtsklick in der Liste oder
mit Strg+L.

![Zum Lied nachschlagen](docs/nachschlagen.png)

*Text im Bild: Artikel [„Eye of the Tiger (Lied)“](https://de.wikipedia.org/wiki/Eye_of_the_Tiger_(Lied)), Wikipedia,
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/deed.de)*

- **Links** stehen die Veröffentlichungen laut MusicBrainz, die älteste zuerst. Grün ist, was im ersten Jahr
  erschien (ohne Sampler), und das erste reguläre Album. **Jahr** übernimmt nur das Jahr, **Album + Jahr** auch das Album. Das Titelbild bleibt dabei, wie es ist.
- **Rechts** steht der Wikipedia-Artikel über das Lied, falls es einen gibt.
- **Darunter** ist Platz für eigene Infos fürs Online-Quiz. Der Link zum Artikel wird als Quelle vorgeschlagen.
- **Oben** öffnen Knöpfe die passende Suche bei Google, Wikipedia, Discogs oder YouTube im eigenen Browser.

Alles lässt sich dort auch von Hand ändern. In die Datei kommt es wie immer erst mit **Aktualisieren**.

### Angaben suchen und prüfen

Können Künstler, Titel und Jahr stimmen, und welche Genres und Filme fehlen? **Angaben suchen und prüfen** beantwortet das
für viele Lieder auf einmal: unter **Werkzeuge**, mit einem Rechtsklick in der Liste oder im Bereich **Ausschnitte** für die
angekreuzten Lieder. Überschrieben wird dabei nichts: Alles Gefundene steht als Vorschlag unter dem jetzigen Wert.

![Angaben suchen und prüfen](docs/pruefen.png)

Was gesucht wird, lässt sich oben ankreuzen:

- **Künstler, Titel und Jahr** werden verglichen. Erkannt werden ein falsches Jahr, vertauschte Künstler und Titel sowie
  Schreibfehler. Verglichen werden nur die Angaben, nicht die Musik: Steckt in der Datei ein ganz anderes Lied, fällt das
  nicht auf.
- **Genre** wird nur gesucht, wo es fehlt.
- **Film/Serie** ebenso: erkannt am Albumnamen oder an einem Soundtrack, auf dem das Lied in den ersten beiden Jahren
  erschienen ist.

| Ergebnis | Bedeutung |
|---|---|
| passt | MusicBrainz oder Wikipedia bestätigt die Angaben. |
| Vorschlag | Falsch ist nichts, aber es gibt einen Vorschlag, zum Beispiel für ein fehlendes Genre. |
| zweifelhaft | Beide sagen etwas anderes. Darunter steht ein Vorschlag, daneben die Quelle. |
| nicht gefunden | Kein Dienst kennt das Lied. Falsch muss es deshalb nicht sein. |
| keine Antwort | Der Dienst war überlastet. **Suchen und prüfen** fragt nur bei diesen Liedern noch einmal. |

- Ein Klick auf einen Vorschlag übernimmt ihn. Passen mehrere, zum Beispiel weil sich die Quellen widersprechen, stehen sie
  untereinander, der wahrscheinlichste oben. **Alle Vorschläge übernehmen** nimmt bei jedem Lied die obersten. **Stimmt so** verwirft
  die Vorschläge für ein Lied.
- Während der Suche steht unten, was das Programm gerade tut. Je Lied dauert es einige Sekunden, bei überlastetem Dienst auch
  länger als eine Minute. **Abbrechen** behält, was schon gefunden ist.
- Gemeint ist das Jahr der ersten Veröffentlichung. Ein anderes wird als „Originaljahr“ vorgeschlagen, das Jahr des Albums
  bleibt.
- Ein Doppelklick auf Künstler, Titel, Jahr, Genre, Film oder Album ändert den Wert gleich im Fenster: Eingabe übernimmt, Esc
  verwirft. Ist ein Lied nur als Single erschienen, leert ✖ neben dem Album das Feld; Jahr und Tracknummer bleiben dabei, wie sie sind.
- Die Ergebnisse stehen auch in der Spalte „Prüfung“ und gelten, bis der Ordner neu eingelesen wird.

### Claude mithelfen lassen

Was MusicBrainz und Wikipedia nicht klären, kann [Claude](https://claude.ai) nachschlagen und dabei gleich Wissenswertes
für das Quiz sammeln. Consigliere bringt dafür einen MCP-Server mit. Claude macht nur Vorschläge; was davon übernommen
wird, entscheidet man in Consigliere.

![Vorschläge von Claude](docs/claude.png)

1. Einmal verbinden: **Hilfe → Mit Claude verbinden** zeigt den Befehl für Claude Code und den Eintrag für die Claude-App.
   Nach der Installation als Paket lautet er:

   ```sh
   claude mcp add --scope user consigliere -- /usr/bin/consigliere --mcp
   ```

2. Unter **Angaben suchen und prüfen** auf **Für Claude freigeben** klicken. Freigegeben werden die Lieder, die dort gerade zu sehen
   sind.
3. Claude bitten, zum Beispiel: „Sieh dir die Lieder an, die ich in Consigliere freigegeben habe. Prüfe Künstler, Titel und
   Jahr der unklaren. Schlage Kategorien, Film oder Serie, das Originalalbum und Titelbilder vor, wo sie fehlen oder von
   einem Sampler stammen. Erschien ein Lied nur als Single, schlage vor, das Album zu leeren. Ergänze zu jedem Lied ein bis
   zwei interessante Infos.“
4. Bei geöffnetem Consigliere erscheinen die Vorschläge nach wenigen Sekunden, sonst beim nächsten Start. Künstler, Titel,
   Jahr, Genre, Film/Serie und Album stehen als Vorschlag in der Liste, neue Infos hinter 💡 neben dem Lied. Dort lassen sie
   sich übernehmen oder verwerfen.

- **Titelbilder** schlägt Claude als Link vor. Geladen werden sie erst mit **Titelbilder ansehen** oder **Bild?**, dann
  lassen sie sich ansehen und mit einem Klick übernehmen. Das Programm verkleinert sie dabei. Für ein öffentliches Quiz bitte
  die Bildrechte beachten.
- **Kategorien** ersetzen das ganze Feld „Genre“, mehrere durch Komma getrennt. Claude erfährt, welche es bei den
  freigegebenen Liedern schon gibt.
- Mit dem **Album** kommt auch dessen Jahr. Track, Disc und Albumkünstler werden angepasst, falls sie ausgefüllt sind. Das
  Jahr fürs Quiz wird dadurch nie später.
- Erschien ein Lied nur als Single, kann Claude **Album leeren (nur Single)** vorschlagen. Dabei ändert sich nur der Albumname.
- Claude sieht von jedem freigegebenen Lied Dateiname, Künstler, Titel, Jahr, Album, Genre, Film/Serie, ob ein Titelbild da
  ist, das Ergebnis der Prüfung und die eigenen Infos. Diese Angaben gehen an Anthropic. Die Musik und die Ordner bekommt Claude nicht.
- Der Server kann keine Musikdateien lesen oder ändern. **Freigabe beenden** nimmt Claude den Zugriff wieder.
- Auch Claude kann sich irren, deshalb gehört zu jedem Jahr, Film, Album und jeder Info ein Link. Am besten kurz hineinsehen.

### Gut zu wissen

- **Jahre bitte prüfen.** Sie stammen aus MusicBrainz, einer von Freiwilligen gepflegten Datenbank. Ein
  übernommenes Jahr steht im üblichen Feld „Originaljahr“. War noch gar kein Jahr eingetragen, kommt es ins Feld „Jahr“.
- **Genres** richten sich nach dem Künstler, nicht nach dem einzelnen Lied.
- **Film/Serie** ist ein eigenes Feld dieses Programms (`FILM`). Andere Programme zeigen es
  möglicherweise nicht an.
- Der Dienst ist manchmal überlastet. Dann dauert die Suche länger oder endet vorzeitig; ein späterer Versuch hilft.

## Sicherheit und Datenschutz

- In der Liste geänderte Angaben kommen erst mit **Aktualisieren** in die Musikdateien. Sind mehrere Dateien betroffen,
  zeigt vorher eine Vorschau jede Änderung. Einige Werkzeuge wirken dagegen sofort, zum Beispiel **Tags entfernen**.
- **Rückgängig** (Strg+Z) stellt die Dateien nach einer Änderung der Tags oder Namen wieder her, auch nach
  **Tags entfernen**. Das geht für die letzten Schritte und nur, bis das Programm beendet wird.
- Gespeichert wird zuerst in eine zweite Datei. Sie ersetzt die alte nur, wenn der Ton unverändert ist und alle Angaben
  richtig angekommen sind.
- Gelöschte und ersetzte Dateien landen im Papierkorb; nur der Export für das Online-Quiz überschreibt seine eigenen
  früheren Dateien.
- Ins Internet geht das Programm nur für die Suche. Gesendet werden die Suchwörter, zum Beispiel Künstler und
  Titel, an [MusicBrainz](https://musicbrainz.org); Titelbilder kommen vom
  [Cover Art Archive](https://coverartarchive.org). „Zum Lied nachschlagen“ und „Angaben suchen und prüfen“ fragen außerdem
  [Wikipedia](https://www.wikipedia.org). Google, Discogs und YouTube erfahren die Suchwörter erst, wenn man dort auf den
  jeweiligen Knopf drückt. Von Claude
  vorgeschlagene Titelbilder lädt das Programm erst nach einem Klick von der vorgeschlagenen Adresse. Claude erfährt nur etwas über Lieder, die man selbst freigibt. Musikdateien werden nie übertragen.
- Ist die Paketquelle eingetragen, fragt das System wie bei allen anderen Quellen regelmäßig bei GitHub nach neuen
  Fassungen.

## Stand

- Entwickelt und erprobt unter Linux. Die Fassungen für Windows und macOS werden automatisch gebaut, ausprobiert
  hat sie noch niemand.
- Für APE, MPC und OFR fehlt noch die Probe mit echten Dateien, ebenso für das Umwandeln nach Musepack. Hier
  am besten zuerst mit Kopien arbeiten.

Die Prüfungen laufen mit `cargo test`; einige davon brauchen FFmpeg.

## Technik

Geschrieben in Rust, mit [egui](https://github.com/emilk/egui) für die Oberfläche und
[lofty](https://github.com/Serial-ATA/lofty-rs) für einen Teil der Musikformate.

## Lizenz

[MIT](LICENSE): Das Programm darf frei genutzt, verändert und weitergegeben werden, solange der Urheberhinweis
erhalten bleibt. Die verwendeten Bibliotheken haben eigene Lizenzen; ihre Texte liegen den Downloads bei.
