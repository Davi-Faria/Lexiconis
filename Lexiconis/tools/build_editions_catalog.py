#!/usr/bin/env python3
"""Build data/editions_catalog.tsv from the Perseus Catalog (PerseusDL/catalog_data).

The Perseus Catalog lists, for every work, the printed editions it knows of, keyed by the same CTS
identifiers (tlg0012.tlg001, phi0690.phi003 ...) that Lexiconis uses. This script keeps the
original-language records (versions named *-grc*, *-lat*), formats each one as a one-line citation and
writes a small TSV that is compiled into the program.

Usage (needs only the Python standard library):
    curl -L -o catalog.zip https://codeload.github.com/PerseusDL/catalog_data/zip/refs/heads/master
    python3 tools/build_editions_catalog.py catalog.zip data/editions_catalog.tsv

The catalogue data is licensed CC BY-SA 3.0 US (Perseus Digital Library, Tufts University); see
DATA-LICENCES.md. Re-run the script to refresh the file, then rebuild the program.

Output columns (tab separated): key, year, citation, url
    key       group.work, e.g. tlg0012.tlg001
    year      first four-digit year found in the date (0 if none); used to list newest editions first
    citation  "ed. Editor, Title, Place: Publisher, Date (Series)"
    url       one link to a scan or library record, or empty
"""
import re
import sys
import zipfile
import xml.etree.ElementTree as ET

M = "{http://www.loc.gov/mods/v3}"
# preferred order of link labels: stable library / archive records first
LINK_ORDER = ["HathiTrust", "Open Content Alliance", "OpenContentAlliance", "SLUB", "WorldCat", "Worldcat",
              "Perseus", "LC Permalink", "Open Library", "OpenLibrary", "GoogleBooks", "Google Books"]


def clean(s):
    return " ".join((s or "").split())


def tidy(s):
    s = clean(s)
    s = re.sub(r"\s+([,.;:])", r"\1", s)
    return s.strip(" /:;,")


def person(name):
    """'Allen, Thomas W. (Thomas William)' -> 'Thomas W. Allen'"""
    n = re.sub(r"\([^)]*\)", "", name)
    n = re.sub(r"\b(?:b\.|d\.|ca\.|fl\.)?\s*\d{3,4}\s*-\s*(?:\d{3,4})?\.?", "", n)  # life dates
    n = clean(tidy(n))
    if "," in n:
        sur, given = n.split(",", 1)
        n = f"{clean(given)} {clean(sur)}"
    return clean(n).strip(",")


def first_text(parent, path):
    el = parent.find(path)
    return clean(el.text) if el is not None and el.text else ""


def date_of(root):
    vals = []
    for oi in root.iter(M + "originInfo"):
        for d in oi.findall(M + "dateIssued"):
            if d.text and clean(d.text):
                vals.append(clean(d.text))
    if not vals:
        return "", 0
    best = vals[0]
    if "," in best:  # '1979, c1903' -> '1979'
        best = best.split(",")[0]
    best = re.sub(r"[\[\]?]", "", best)
    best = re.sub(r"\bc(?=\d)", "", best).strip(" .")
    m = re.search(r"\d{4}", best)
    return best, int(m.group(0)) if m else 0


def place_publisher(root):
    for oi in root.iter(M + "originInfo"):
        pubs = [tidy(p.text) for p in oi.findall(M + "publisher") if p.text and clean(p.text)]
        places = [tidy(pt.text) for pl in oi.findall(M + "place") for pt in pl.findall(M + "placeTerm")
                  if pt.get("type") == "text" and pt.text and clean(pt.text)]
        if pubs or places:
            return (places[0] if places else ""), (pubs[0] if pubs else "")
    return "", ""


def editors(root):
    out = []
    for nm in root.findall(M + "name"):
        roles = [clean(r.text).lower() for r in nm.iter(M + "roleTerm") if r.text]
        if any("editor" in r for r in roles) and not any(r.strip() == "translator" for r in roles if "editor" not in r):
            parts = [p for p in nm.findall(M + "namePart") if p.get("type") not in ("date", "termsOfAddress")]
            if parts and parts[0].text:
                p = person(parts[0].text)
                if p and p not in out:
                    out.append(p)
    if out:
        return out
    # no editor role: use the statement of responsibility ("recensuit Tadeusz Maslowski.")
    for note in root.findall(M + "note"):
        if (note.get("type") or "").startswith("statement of responsibility") and note.text:
            t = tidy(note.text)
            t = re.sub(r"^(?:recensuit|recognovit|edidit|ediderunt|recensuerunt|rec\.|ed\.|edited by|by)\s+", "", t, flags=re.I)
            if 3 < len(t) < 120:
                return [t]
    return []


def title_of(root):
    host = root.find(M + "relatedItem[@type='host']")
    if host is not None:
        ti = host.find(M + "titleInfo")
        if ti is not None and ti.get("type") is None:
            t = first_text(ti, M + "title")
            if t:
                return tidy(t)
    for ti in root.findall(M + "titleInfo"):
        if ti.get("type") in (None, "alternative"):
            t = first_text(ti, M + "title")
            if t:
                return tidy(t)
    return ""


def series_of(root):
    for ri in root.findall(M + "relatedItem"):
        if ri.get("type") == "series":
            for ti in ri.findall(M + "titleInfo"):
                if ti.get("type") not in ("abbreviated", "uniform"):
                    t = first_text(ti, M + "title")
                    if t and ";" not in t:
                        return tidy(t)
    return ""


def link_of(root):
    found = {}
    for u in root.iter(M + "url"):
        t = "".join((u.text or "").split())  # some records wrap the URL over several lines
        if t.startswith("http"):
            found.setdefault(u.get("displayLabel") or "", t)
    for lab in LINK_ORDER:
        if lab in found:
            return found[lab]
    return next(iter(found.values()), "")


def citation(root):
    eds = editors(root)
    if len(eds) > 3:
        eds = eds[:3] + ["et al."]
    title = title_of(root)
    date, year = date_of(root)
    place, pub = place_publisher(root)
    imprint = ": ".join(x for x in (place, pub) if x)
    if date:
        imprint = f"{imprint}, {date}" if imprint else date
    head = []
    if eds:
        head.append("ed. " + " and ".join([", ".join(eds[:-1]), eds[-1]] if len(eds) > 2 else eds))
    if title:
        head.append(title)
    parts = [", ".join(head)] if head else []
    if imprint:
        parts.append(imprint)
    text = ", ".join(p for p in parts if p)
    # "ed. X, Title" reads better as "Title, ed. X"
    if eds and title:
        text = ", ".join(x for x in [title, "ed. " + " and ".join(eds) if len(eds) <= 2 else "ed. " + ", ".join(eds[:-1]) + " and " + eds[-1], imprint] if x)
    series = series_of(root)
    if series:
        text += f" ({series})"
    return clean(text), year


def main(zip_path, out_path):
    zf = zipfile.ZipFile(zip_path)
    rows = {}
    for name in zf.namelist():
        m = re.search(r"/mods/(greekLit|latinLit)/([^/]+)/([^/]+)/([^/]+)/[^/]+\.xml$", name)
        if not m:
            continue
        # original-language versions only (the catalogue also files bilingual editions, such as the Fragmenta
        # historicorum graecorum, under either language, so the language of the collection is not enforced)
        if not re.search(r"-(grc|lat)\d+$", m.group(4)):
            continue
        try:
            root = ET.fromstring(zf.read(name))
        except ET.ParseError:
            continue
        cite, year = citation(root)
        if not cite or len(cite) < 12:
            continue
        # an electronic Latin text that the catalogue attaches to dozens of Greek works (Septuagint, New
        # Testament): not an edition of them
        if cite.startswith("Vulgate Bible, Bible Foundation"):
            continue
        key = f"{m.group(2)}.{m.group(3)}"
        # the same edition is often catalogued under several versions (grc1, grc2 ...): keep one
        rows.setdefault(key, {})
        rows[key].setdefault(cite, (year, link_of(root)))
    with open(out_path, "w", encoding="utf-8", newline="\n") as f:
        f.write("# Editions of Greek and Latin works from the Perseus Catalog (PerseusDL/catalog_data),\n")
        f.write("# Perseus Digital Library, Tufts University. Licence: CC BY-SA 3.0 US. Generated by tools/build_editions_catalog.py.\n")
        f.write("# key<TAB>year<TAB>citation<TAB>url\n")
        n = 0
        for key in sorted(rows):
            for cite, (year, url) in sorted(rows[key].items(), key=lambda kv: (-kv[1][0], kv[0])):
                f.write(f"{key}\t{year}\t{cite}\t{url}\n")
                n += 1
    print(f"{len(rows)} works, {n} editions -> {out_path}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])
