# Licences and attribution of the texts

This program contains **no texts**. It downloads them, at your request, from public repositories and
builds a search index on your own computer. The texts keep their own licences. The program's MIT licence
(see `LICENSE`) covers the program code, the small author/date table in `data/authors.csv` and the
hand-checked list of standard editions in `data/editions.csv`.

It does contain one small data file that is **not** under the MIT licence: `data/editions_catalog.tsv`
(compiled into the program) is a reformatted extract of the **Perseus Catalog**
(https://github.com/PerseusDL/catalog_data, Copyright 2013 The Perseus Digital Library, Tufts University),
licensed under **Creative Commons Attribution-ShareAlike 3.0 United States**. It lists editions of Greek and
Latin works and feeds the *Editions to consult* column. Excel exports that use it credit it on the
*Sources & licences* sheet. `tools/build_editions_catalog.py` regenerates the file.

| Collection | Source | Licence (as stated by the project) |
|---|---|---|
| First Thousand Years of Greek | https://github.com/OpenGreekAndLatin/First1KGreek (Open Greek and Latin, University of Leipzig) | CC BY-SA 4.0 |
| Perseus Greek Literature | https://github.com/PerseusDL/canonical-greekLit (Perseus Digital Library, Tufts University) | mostly CC BY-SA 4.0; some files CC BY-NC-SA: check each file's header |
| Perseus Latin Literature | https://github.com/PerseusDL/canonical-latinLit (Perseus Digital Library, Tufts University) | mostly CC BY-SA 4.0; some files CC BY-NC-SA: check each file's header |
| Patrologia Latina (optional, ~1.5 GB download) | https://github.com/OpenGreekAndLatin/patrologia_latina-dev (Open Greek and Latin, University of Leipzig; edition of Migne's *Patrologia Latina*) | CC BY-SA 4.0 (stated in each file's header) |
| I.Sicily (optional) | https://github.com/ISicily/ISicily (Jonathan Prag and colleagues, University of Oxford; https://sicily.classics.ox.ac.uk) | CC BY 4.0 |
| Papyri.info (optional) | https://github.com/papyri/idp.data: Duke Databank of Documentary Papyri (DDbDP), Heidelberg HGV metadata, Digital Corpus of Literary Papyri (DCLP), translations (https://papyri.info) | CC BY 3.0 (stated in each file's header) |
| Dead Sea Scrolls, Hebrew and Aramaic (optional) | https://github.com/ETCBC/dss (version 2.0.1): transcriptions by Martin G. Abegg, Jr. (data files), converted by Jarod Jacobs, Martijn Naaijer and Dirk Roorda in the CACCHT project (Creating Annotated Corpora of Classical Hebrew Texts) | **CC BY-NC 4.0: non-commercial use only.** Nothing is bundled; the files are downloaded when you install the collection. `data/dss-scroll-names.json` (common names of some scrolls) is part of the program under the MIT licence |
| Lemma data | Universal Dependencies treebanks: UD_Ancient_Greek-Perseus, UD_Ancient_Greek-PROIEL, UD_Latin-Perseus, UD_Latin-PROIEL, UD_Latin-ITTB, UD_Latin-LLCT, UD_Latin-UDante (https://universaldependencies.org); and MorphGNT, https://github.com/morphgnt/sblgnt (lemmas of the Greek New Testament) | CC BY-SA / CC BY-NC-SA, depending on the treebank: see each repository |

| Editions to consult (bundled data) | Perseus Catalog, https://github.com/PerseusDL/catalog_data (Perseus Digital Library, Tufts University) | CC BY-SA 3.0 US |
| Short meanings | Liddell-Scott-Jones and Lewis & Short, Perseus Digital Library, https://github.com/PerseusDL/lexica (excerpted automatically; funding from The National Endowment for the Humanities) | CC BY-SA 4.0 |

Please check the licence file of every repository before you republish anything derived from it.
"Non-commercial" (NC) licences apply to some Perseus and treebank material.

Every Excel export includes a sheet **Sources & licences** with the collections used and their attribution.

## Not included

* **TLG** (Thesaurus Linguae Graecae) and the **Loeb Classical Library** (digital or print) are licensed
  products. Their texts cannot be redistributed or bundled, and this program does not read them.
* If you hold a legitimate copy of other texts (plain text, TEI/EpiDoc XML, PDF with selectable text),
  you can index them privately with *Sources → Add your own texts*.

## Font

The desktop window bundles the **Cardo** font (`assets/fonts/Cardo-Regular.ttf`, David J. Perry),
licensed under the SIL Open Font License 1.1 (`assets/fonts/OFL.txt`).
