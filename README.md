# Lexiconis

An offline search tool for Greek and Latin primary sources (and, as an optional collection, the Hebrew and Aramaic Dead Sea Scrolls), in the spirit of TLG / Perseus word search.
One program for Windows, macOS and Linux, with no installer and nothing else to install. It downloads
open-licensed texts once, indexes them on your computer, and then searches them in milliseconds.

It has two interfaces that use the same search engine and the same texts:

* **A desktop window** (the default; built with egui), with polytonic Greek shown in a bundled font.
* **A browser interface** (`glsearch --web`), the same features in your web browser.

## What it does

* **Word search with many variations:** whole word, begins/ends with, contains, wildcards, regular
  expressions, exact phrase, words near each other, all forms of a word (lemma).
* **Citation-ready results:** reference (e.g. *Iliad* 1.1, Plato 327a), CTS URN, author, conventional
  date, the words around the hit, an aligned English translation when one is installed, and links to
  the passage in Scaife Viewer and the word in Logeion (LSJ and other dictionaries).
* **A passage reader** that shows the surrounding lines with the translation.
* **Export to Excel (.xlsx) or CSV**, including a *Sources & licences* sheet. Each row also names the **printed
  edition the digital text was made from** (read from the file's own header, with a link to a scan where there
  is one) and lists **editions to consult** for further research.
* **Inscriptions and papyri:** Greek and Latin inscriptions of Sicily and the papyri.info corpora.
* **Hebrew and Aramaic:** the Dead Sea Scrolls (about 1,000 manuscripts, ~390,000 words) as an optional
  collection in the Store, searched like the Greek and Latin texts (see *Hebrew and Aramaic* below).
* **Your own texts:** plain text, TEI/EpiDoc XML, PDFs with selectable text, or a zip of these. Drag a file or
  folder onto the window to import it.

## Download and run

Download the file for your system from the **Releases** page, unzip it and start `glsearch`
(`glsearch.exe` on Windows). The program window opens. On Linux the window needs a normal desktop
(X11 or Wayland and OpenGL). If the window cannot be opened, the program starts the browser version
automatically; you can also ask for it with `glsearch --web` (a console window then shows the address,
something like `http://127.0.0.1:8765/`; it only listens on your own computer).

The programs are not code-signed, so your system may warn you the first time:

* **Windows:** SmartScreen → *More info* → *Run anyway*.
* **macOS:** right-click the file → *Open*; or run `xattr -d com.apple.quarantine glsearch` in Terminal.
* **Linux:** `chmod +x glsearch` first.

### First run: get some texts

Open the **Store** tab and press *Download & index* for the collections you want. They are downloaded
from GitHub, indexed on your computer and stored in the data folder shown at the bottom of that tab.

| Collection | Contents | Roughly (measured while developing) |
|---|---|---|
| First Thousand Years of Greek | 1,100+ Greek works, ~23 million words: late antiquity, the Church Fathers, and the **Septuagint** (58 books; 14 of them also in a second edition) | 210 MB download, ~1 minute to index, ~390 MB on disk |
| Perseus Greek | ~800 works (Homer, tragedy, historians, Plato, Aristotle, orators, the **New Testament** …), many aligned English translations | ~30 seconds, ~270 MB on disk |
| Perseus Latin | ~360 works (Virgil, Cicero, Caesar, Livy, Ovid, Tacitus …), aligned translations | ~15 seconds, ~140 MB on disk |
| Patrologia Latina (optional) | Migne's Latin Church Fathers and medieval authors, ~21 million words, OCR-based edition (expect errors) | **~1.5 GB download**, ~15 seconds to index, ~230 MB on disk |
| I.Sicily (optional) | ~3,900 Greek and Latin inscriptions of ancient Sicily, with line numbers, dates and English translations | small download, ~3 seconds to index, ~4 MB on disk |
| Papyri.info (optional) | ~60,000 documentary papyri (DDbDP, with titles and dates from the HGV) and ~2,300 literary papyri (DCLP), ~5 million words, ~7,700 translations | ~600 MB download, ~75 seconds to index, ~145 MB on disk |
| Dead Sea Scrolls, Hebrew and Aramaic (optional) | ~1,000 biblical and non-biblical manuscripts from Qumran and other Judean Desert sites (Martin Abegg's transcriptions in the CACCHT / ETCBC dataset, `ETCBC/dss`), one passage per manuscript line, with their lexemes | ~53 MB download, a few seconds to index, ~12 MB on disk. **CC BY-NC 4.0: non-commercial use only** |
| Lemma data | Universal Dependencies treebanks, MorphGNT, LSJ and Lewis & Short; enables *All forms of the word* and the reader’s hover pop-up | larger download because of the dictionaries (size not yet measured) |

All the text collections together need on the order of 2 GB of memory while the program runs (an
estimate; they were measured separately). First Thousand Years of Greek is Greek only; Latin comes from
Perseus and the Patrologia Latina. Some works appear in more than one collection, and a few (such as the
Septuagint books with two editions) in more than one edition. Use the *Collections* and *Work(s)* filters
(for example `1st1K-grc1`) if you do not want duplicates.

You can also add any public GitHub repository that uses the CTS layout (a `data/` folder with
TEI/EpiDoc files), for example `OpenGreekAndLatin/csel-dev` (not tested), or index a folder or a GitHub
"Download ZIP" file you already have.

### Other resources

* **Septuagint:** included in First Thousand Years of Greek (above). Rahlfs' 1935 edition in the CCAT
  electronic version is under a restrictive licence that does not allow redistribution, so it is not
  included; if you have it legitimately you can index it yourself.
* **Not included:** TLG and the Loeb Classical Library (licensed products), and the PHI Latin texts.
* **Inscriptions and papyri:** I.Sicily and Papyri.info are included as optional collections (above).
  Other epigraphic databases (for example the Heidelberg EDH or the PHI Greek inscriptions) are not included.

## Searching

| You type | Result |
|---|---|
| `λόγος`, `λογος`, `Λόγος` | the word, accents/case/final sigma ignored (tick *Accents must match* to be strict) |
| `logos` or `lo/gos` | plain letters or TLG Beta Code are converted to Greek (and `logos` is also searched in Latin) |
| `vir` | Latin: *u/v* and *i/j* are the same letter, so this also finds *uir*; optional `-que/-ne/-ve` |
| `ἀρετ*`, `*ουσ`, `am?r` | `*` = any letters, `?` = one letter |
| match type *Begins with / Ends with / Contains* | stems, endings, fragments |
| match type *All forms (lemma)* | type any form; every attested form of that lemma is searched and listed |
| match type *Regular expression* | tested against single words, lower case, without accents |
| several words | exact phrase (also across verse lines), near each other (N words), all in one passage, or any |

The α β γ button opens an on-screen keyboard with Greek letters and accents (it adds to the end of the
search box). Filters: author, work (title or CTS id), collection, language, date range (negative years
are BC; `500 BC` also works). Results can be sorted by collection, date or author and narrowed by clicking
an author or work in the summary above the results.

## How references, translations and dates work (read this before citing)

* **References** come from the structure of the TEI files (book / chapter / section, verse lines,
  Stephanus-style milestones). Where a text has no fine structure, very long passages are cut into
  chunks of about 150 words that share the same reference. Texts with no citation structure at all (most of
  the Patrologia Latina) are located by paragraph number of the digital edition (`¶12`), which is not a
  traditional citation. Plain-text and PDF imports are numbered by paragraph or line.
* **Inscriptions and papyri** are cited by line (`r.1` = recto line 1, `ii.16` = column ii line 16). Line
  endings in the middle of a word are rejoined, restored text (`supplied`) and expanded abbreviations are
  included in the searchable text, deleted text is not. Dates come from the editors (I.Sicily) or the HGV
  (papyri) and are usually ranges, for example AD 201–300. Papyri.info translations are English in most
  cases but some are Italian, German or French; the language is shown with the translation.
* **Translations** are matched by work. For each hit the program shows the translation unit that starts at
  or before the passage (for Perseus translations that is often a "card" of several lines). It is an
  alignment aid, not a line-by-line parallel text.
* **Source edition and editions to consult** (two extra groups of columns in the export, and a *Source and
  editions* section under each result). *Source edition (file header)* is whatever the XML file says
  about the book, manuscript or object it was made from: author, editor, place, publisher, year, volume,
  series, and a link to a scan (Internet Archive, HathiTrust) when the file has one. For papyri.info files
  it is the publication cited in the file (for example *P.Prag. 1 109 Vo (1988)*); for I.Sicily it is the
  I.Sicily record and the object. This is the edition *behind the words you searched*, which is often an old
  public-domain edition: check it against a modern critical edition before you cite it. Labels such as
  *ed.* and *trans.* are copied from the file's markup, which is not always consistent (Loeb volumes are
  sometimes tagged *ed.* and sometimes *trans.*).
  *Editions to consult* combines three things, in this order: editions the file itself lists (the
  publications recorded in each I.Sicily inscription, the other citations in a papyri.info file); a short
  hand-checked list of standard modern critical editions (Oxford Classical Texts, Teubner, the Göttingen
  Septuagint ...) for major works, `data/editions.csv`; and, tagged *[Perseus Catalog]*, up to six more
  editions the Perseus Catalog records for the work, newest first (`data/editions_catalog.tsv`; their links
  come from the catalogue and may be out of date). The lists are **incomplete**: the hand-checked list covers
  only major works, and the catalogue is strongest for older, public-domain editions. An empty cell means
  that nothing is recorded, not that no edition exists. To add your own, create a file named `editions.csv`
  in the data folder with lines of the form `keys;edition text` (keys are CTS ids separated by `|`: a work
  such as `tlg0012.tlg001`, or a whole group such as `tlg0031`); your lines are listed first and no
  re-indexing is needed. This version stores the source edition in the index, so collections
  indexed with an earlier version (and your own imported files) must be installed or added again once; the
  program says "re-index it" for an old index.
* **Dates** come from a built-in table of conventional author dates (`data/authors.csv`). They are
  approximate, pseudepigrapha are left undated on purpose, and authors that are not in the table have no
  date (many Patrologia Latina authors, for example). To change or extend the table, create a file named
  `authors.csv` in the data folder with lines of the form `aliases;Display name;from year;to year`
  (aliases separated by `|`, negative years are BC; see `data/authors.csv`) and re-index the collection.
* **Hover pop-up in the reader:** rest the pointer on a Greek or Latin word to see its dictionary
  form, a short meaning and its grammar. Install (or *Update*) the lemma data first. The word is looked
  up by itself, not in context, so an ambiguous form lists several analyses. The short meanings are
  extracted automatically from the first senses of LSJ and Lewis & Short.
* **Lemma search** relies on word forms found in the treebanks and MorphGNT (about 1.6 million words).
  Forms that never occur there are not found; use *Begins with* or wildcards to catch them. A few
  annotation errors remain in the treebanks.
* **Author names** are the catalogue names of the source collection, replaced by a standard name when the
  author is in the date table.

## Hebrew and Aramaic (Dead Sea Scrolls)

Install *Dead Sea Scrolls (Hebrew and Aramaic)* in the **Store** tab. Nothing is bundled: the 20 small data
files of the `ETCBC/dss` dataset (version 2.0.1) are downloaded and indexed on your computer. The collection is
licensed **CC BY-NC 4.0**, so it is for non-commercial use only.

* **Texts and citations.** One document per manuscript (`1QS`, `4Q161`, `Mas1k` ... with a common name where the
  program knows one), one passage per manuscript line, cited as `fragment-or-column:line`, with the biblical verse
  in brackets for biblical manuscripts, for example `3:7 (Is 61:1)`. The author field says *Dead Sea Scrolls
  (Bible manuscripts)* or *Dead Sea Scrolls (non-biblical)*, so you can type `non-biblical` or `Bible` in the
  *Author(s)* filter. The dataset has no dates, so the texts are undated.
* **Typing Hebrew.** Type or paste Hebrew, or use the **א ב ג** button for an on-screen keyboard. Points,
  cantillation marks and final letters are ignored: `עין` finds `עינ`.
* **Prefixes.** Hebrew and Aramaic write ו ה ב כ ל מ ש in front of a word. A whole-word search finds only the word
  as written; tick *Hebrew/Aramaic: also with prefixes* to find it with one to three of these letters in front.
* **All forms of a word.** The match type *All forms (lemma)* uses the lexemes of the dataset: type a form and every
  written form of the same lexeme is searched and listed. As for Greek and Latin, a form that belongs to several
  lexemes searches all of them (the list under the result count shows what was searched).
* **Supplied text.** Letters that an editor restored are written in square brackets, `ו[יאמר]`, and a word supplied
  in full as `[יאמר]`; `[…]` is a gap. *Supplied (bracketed) text* can leave out the words supplied in full, or
  every word with any supplied letter. The option works on any text that marks restorations with square brackets.
* **Language.** Hits are marked HEB or ARC (Hebrew or Aramaic, by the words of each line); the *Language* filter
  has *Hebrew only* and *Aramaic only*. The default, *Any language*, searches every installed collection.
* **Display.** Hebrew is shown from right to left. If you import your own Hebrew or Aramaic texts, choose the
  language when you import them; Hebrew PDFs often extract with the letters in reverse order, so a text file is
  safer.
* **What is not here (yet).** The reading of biblical parallels and the word statistics of the earlier
  stand-alone Dead Sea Scrolls program are not part of Lexiconis. The dataset is a transcription; check
  readings against the editions and the photographs before you cite them.

## Your own texts and PDFs

*Store → Add your own texts* accepts `.txt`, TEI/EpiDoc `.xml`, `.pdf` and `.zip` (in the window, drag
a file or folder onto it or type its path). Give an author, a language and optionally a date so that results
can be filtered and cited. For PDFs, the text must be selectable (not a scan; scans need OCR first), and
old non-Unicode Greek fonts often extract as nonsense. The program warns if the extracted text looks
garbled. PDF passages are numbered by paragraph, not by page.

**TLG and the Loeb Classical Library cannot be included.** They are licensed products; their texts are not
open data and may not be copied into another tool. If you have legitimate exports of other texts, index them
privately as above.

## Command line (optional)

```
glsearch                                   open the program window
glsearch --web [--port 8765] [--no-browser]   use the browser interface
glsearch --data-dir FOLDER                 keep texts and indexes in FOLDER
glsearch download first1k|perseus-greek|perseus-latin|patrologia-latina|isicily|papyri-info|owner/repo
glsearch lemmas
glsearch import-dir FOLDER --name "My texts" --lang grc --author "Plato"
glsearch import-zip FILE.zip --name "Some repository"
glsearch docs                              list every installed text (tab-separated)
glsearch search "arma virumque" --lang lat --limit 5
```

On Windows the program is a window application; when you run these commands from a terminal their output
appears in that terminal.

## Build from source

Install Rust 1.95 or newer (https://rustup.rs), then:

```
cargo build --release
cargo test --release
```

The program is `target/release/glsearch`. The web page and the font are embedded in the program. For a
smaller program without the desktop window (browser interface only):
`cargo build --release --no-default-features --features pdf`.

### Publishing downloads for all systems

`.github/workflows/release.yml` builds Windows, macOS (Apple Silicon and Intel) and Linux packages.
Push the project to GitHub, then create a release by pushing a version tag:

```
git tag v0.1.0
git push origin v0.1.0
```

The packages appear on the repository's **Releases** page. If a job fails, open the failed step in the
repository's **Actions** tab to see why.

## Known limitations

* Not code-signed (see the warnings above).
* Only collections in TEI/EpiDoc with CTS metadata get full author/work/translation information.
* Searching the translations themselves is not implemented; translations are shown next to Greek/Latin hits.
* No statistics and no parallel reader (by design for this version).
* A search for a very common word sorted by *date* has to scan everything and can take several seconds.
* In the desktop window the on-screen keyboards add characters at the end of the search box.
* Hebrew and Aramaic: there is no morphological pop-up in the reader (no Hebrew morphology is installed), and
  the desktop window shows a very long hit as several lines of its own rather than wrapping it. Texts in Greek
  and Hebrew on one line are laid out by the first letter of the line, so a line that begins with Greek is
  shown left to right.

## Licences

Program: MIT (`LICENSE`). Texts keep their own licences and the font is under the SIL Open Font License:
see `DATA-LICENCES.md`.
