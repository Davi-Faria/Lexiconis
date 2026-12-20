"use strict";
const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

async function api(path, body, method) {
  const opts = { method: method || (body !== undefined ? "POST" : "GET"), headers: { "X-GLS": "1" } };
  if (body !== undefined) opts.body = typeof body === "string" || body instanceof Blob ? body : JSON.stringify(body);
  const r = await fetch(path, opts);
  if (!r.ok) {
    let msg = r.statusText;
    try { msg = (await r.json()).error || msg; } catch (e) { /* ignore */ }
    throw new Error(msg);
  }
  return r;
}
const apiJson = async (path, body) => (await api(path, body)).json();

// ------------------------------------------------------------------ tabs
document.querySelectorAll(".tab").forEach((b) =>
  b.addEventListener("click", () => {
    document.querySelectorAll(".tab").forEach((x) => x.classList.toggle("active", x === b));
    document.querySelectorAll(".panel").forEach((p) => (p.hidden = p.id !== "tab-" + b.dataset.tab));
    if (b.dataset.tab === "sources") refreshStatus();
  })
);
$("quit").addEventListener("click", async () => {
  if (!confirm("Stop the program? You can start it again later.")) return;
  try { await api("/api/quit", {}); } catch (e) { /* server stops */ }
  document.body.innerHTML = '<p style="padding:2rem;font:1.1rem system-ui">The program has stopped. You can close this tab.</p>';
});

// ------------------------------------------------------------------ keyboard
const GREEK = "α β γ δ ε ζ η θ ι κ λ μ ν ξ ο π ρ σ τ υ φ χ ψ ω".split(" ");
const MARKS = [["\u0301", "acute"], ["\u0300", "grave"], ["\u0342", "circumflex"], ["\u0313", "smooth breathing"], ["\u0314", "rough breathing"], ["\u0308", "diaeresis"], ["\u0345", "iota subscript"]];
function buildKeyboard() {
  const kb = $("keyboard");
  kb.innerHTML = "";
  for (const g of GREEK) kb.appendChild(keyBtn(g, g, () => insertAtCursor(g)));
  const sep = document.createElement("span"); sep.className = "sep"; kb.appendChild(sep);
  for (const [m, name] of MARKS) {
    const b = keyBtn("◌" + m, name, () => addMark(m));
    b.classList.add("dia");
    kb.appendChild(b);
  }
}
function keyBtn(label, title, fn) {
  const b = document.createElement("button");
  b.type = "button"; b.textContent = label; b.title = title;
  b.addEventListener("mousedown", (e) => e.preventDefault());
  b.addEventListener("click", fn);
  return b;
}
function insertAtCursor(t) {
  const el = $("q");
  const s = el.selectionStart ?? el.value.length, e = el.selectionEnd ?? s;
  el.value = el.value.slice(0, s) + t + el.value.slice(e);
  el.setSelectionRange(s + t.length, s + t.length);
  el.focus();
}
function addMark(m) {
  const el = $("q");
  const s = el.selectionStart ?? el.value.length;
  if (s === 0) return;
  const before = el.value.slice(0, s), after = el.value.slice(s);
  const nb = (before + m).normalize("NFC");
  el.value = nb + after;
  el.setSelectionRange(nb.length, nb.length);
  el.focus();
}
const HEBREW = "א ב ג ד ה ו ז ח ט י כ ך ל מ ם נ ן ס ע פ ף צ ץ ק ר ש ת".split(" ");
function buildHebrewKeyboard() {
  const kb = $("keyboard-he");
  kb.innerHTML = "";
  kb.dir = "rtl";
  for (const h of HEBREW) kb.appendChild(keyBtn(h, h, () => insertAtCursor(h)));
}
$("kbtoggle").addEventListener("click", () => { $("keyboard").hidden = !$("keyboard").hidden; });
$("hbtoggle").addEventListener("click", () => { $("keyboard-he").hidden = !$("keyboard-he").hidden; });

// Hebrew and Aramaic are written right to left; the browser orders the words itself when the element says so
const isRtl = (l) => l === "heb" || l === "arc";
const langAttr = (l) => ({ grc: "grc", lat: "la", heb: "he", arc: "arc" }[l] || "la");
const dirAttr = (l) => (isRtl(l) ? ' dir="rtl"' : "");
const hasHebrew = (s) => /[\u0590-\u05FF]/.test(s || "");

// ------------------------------------------------------------------ form state
const fieldIds = ["q", "mode", "multi", "near", "lang", "recon", "authors", "works", "date_from", "date_to", "context", "sort", "limit"];
const boxIds = ["diacritics", "enclitics", "elision", "prefixes", "undated", "translations"];
function parseYear(s) {
  s = (s || "").trim();
  if (!s) return null;
  const m = s.match(/^(AD|CE|A\.D\.)?\s*([-−]?\s*\d+)\s*(BC|BCE|B\.C\.|AD|CE|A\.D\.)?$/i);
  if (!m) return NaN;
  let n = parseInt(m[2].replace("−", "-").replace(/\s/g, ""), 10);
  if (m[3] && /^b/i.test(m[3])) n = -Math.abs(n);
  return n;
}
function collect() {
  const split = (s) => s.split(",").map((x) => x.trim()).filter(Boolean);
  const df = parseYear($("date_from").value), dt = parseYear($("date_to").value);
  if (Number.isNaN(df) || Number.isNaN(dt)) throw new Error("Dates must be years such as -500, 500 BC or AD 200.");
  const all = [...document.querySelectorAll("#collections input")];
  const chosen = all.filter((c) => c.checked).map((c) => c.value);
  return {
    q: $("q").value.trim(), mode: $("mode").value, multi: $("multi").value, near: +$("near").value || 10,
    lang: $("lang").value, diacritics: $("diacritics").checked, enclitics: $("enclitics").checked, elision: $("elision").checked,
    prefixes: $("prefixes").checked, recon: $("recon").value,
    authors: split($("authors").value), works: split($("works").value),
    corpora: chosen.length === all.length ? [] : chosen,
    date_from: df, date_to: dt, include_undated: $("undated").checked,
    context: +$("context").value || 8, translations: $("translations").checked,
    sort: $("sort").value, limit: +$("limit").value || 100, offset: 0,
  };
}
function saveState() {
  const st = {};
  fieldIds.filter((i) => i !== "q").forEach((i) => (st[i] = $(i).value));
  boxIds.forEach((i) => (st[i] = $(i).checked));
  try { localStorage.setItem("gls-state", JSON.stringify(st)); } catch (e) { /* ignore */ }
}
function loadState() {
  try {
    const st = JSON.parse(localStorage.getItem("gls-state") || "{}");
    for (const [k, v] of Object.entries(st)) {
      const el = $(k);
      if (!el) continue;
      if (typeof v === "boolean") el.checked = v; else el.value = v;
    }
  } catch (e) { /* ignore */ }
}
function updateMultiUi() {
  $("nearwrap").style.display = $("multi").value === "near" ? "" : "none";
  const words = $("q").value.trim().split(/\s+/).filter(Boolean).length;
  $("multi").disabled = words < 2 || $("mode").value === "regex";
}
["multi", "mode"].forEach((i) => $(i).addEventListener("change", updateMultiUi));
$("q").addEventListener("input", updateMultiUi);

// ------------------------------------------------------------------ searching
let lastQuery = null;
$("form").addEventListener("submit", (e) => { e.preventDefault(); runSearch(0); });

async function runSearch(offset) {
  let q;
  try { q = collect(); } catch (e) { return setStatus(e.message, true); }
  if (!q.q) return setStatus("Type a word or phrase to search for.", true);
  q.offset = offset || 0;
  lastQuery = q;
  saveState();
  setStatus("Searching …");
  $("go").disabled = true;
  try {
    const r = await apiJson("/api/search", q);
    renderResults(r, q);
  } catch (e) {
    setStatus(e.message, true);
    clearResults();
  } finally {
    $("go").disabled = false;
  }
}
function setStatus(t, err) { const s = $("status"); s.textContent = t; s.className = "status" + (err ? " err" : ""); }
function clearResults() {
  ["expansions", "resultbar", "facets", "pager"].forEach((i) => ($(i).hidden = true));
  $("results").innerHTML = "";
}

function ctxHtml(h) {
  const startsPunct = /^[\p{P}\p{S}]/u;
  const slashes = (s) => esc(s).replace(/ \/ /g, ' <span class="sl">/</span> ');
  let html = "";
  if (h.left) html += slashes(h.left) + " ";
  html += "<mark>" + slashes(h.hit) + "</mark>";
  if (h.right) html += (startsPunct.test(h.right) || h.right.startsWith("/") ? (h.right.startsWith("/") ? " " : "") : " ") + slashes(h.right);
  return html;
}

function renderResults(r, q) {
  setStatus("");
  const notes = (r.notes || []).map(esc).join(" ");
  $("count").textContent = `${r.total.toLocaleString()}${r.truncated ? "+" : ""} match${r.total === 1 ? "" : "es"}  ·  ${r.ms} ms`;
  $("resultbar").hidden = false;
  const ex = $("expansions");
  if (r.expansions && r.expansions.length) {
    ex.hidden = false;
    ex.innerHTML = "<b>Forms searched (lemma data):</b>" + r.expansions.map((e) =>
      `<div><i>${esc(e.lemma)}</i>: <span class="forms lang-grc"${hasHebrew(e.forms[0]) ? ' dir="rtl"' : ""}>${e.forms.slice(0, 80).map(esc).join(", ")}${e.forms.length > 80 ? " …" : ""}</span> <small>(${e.forms.length} forms)</small></div>`).join("") +
      "<small>Only forms found in the treebanks are included. Use ‘Begins with’ or wildcards to catch other forms.</small>";
  } else ex.hidden = true;
  if (notes) { setStatus(notes); }
  if (!r.total) { setStatus(notes || "No matches. Try fewer words, ‘Begins with’, wildcards, or all forms of the word."); }

  const f = $("facets");
  const chips = [];
  if (r.facets.authors.length > 1) {
    chips.push('<span class="fl">Narrow to author:</span>' + r.facets.authors.slice(0, 14).map((a) => `<button class="chip" data-author="${esc(a.name)}">${esc(a.name)} (${a.count})</button>`).join(""));
  }
  if (r.facets.works.length > 1) {
    chips.push('<br><span class="fl">or work:</span>' + r.facets.works.slice(0, 14).map((a) => `<button class="chip" data-work="${esc(a.name)}">${esc(a.name)} (${a.count})</button>`).join(""));
  }
  f.innerHTML = chips.join("");
  f.hidden = !chips.length;
  f.querySelectorAll(".chip").forEach((c) => c.addEventListener("click", () => {
    if (c.dataset.author) { $("authors").value = c.dataset.author; $("works").value = ""; }
    else { const [a, ...t] = c.dataset.work.split(" — "); $("authors").value = a; $("works").value = t.join(" — "); }
    $("filters").open = true;
    runSearch(0);
  }));

  $("results").innerHTML = r.hits.map(hitHtml).join("");
  $("results").querySelectorAll("[data-read]").forEach((b) => b.addEventListener("click", () => openPassage(b.dataset.corpus, +b.dataset.read)));
  $("results").querySelectorAll("[data-copy]").forEach((b) => b.addEventListener("click", () => {
    const text = b.dataset.copy;
    (navigator.clipboard ? navigator.clipboard.writeText(text) : Promise.reject()).then(() => flash(b, "Copied"), () => { prompt("Copy this citation:", text); });
  }));
  renderPager(r, q);
  window.scrollTo({ top: $("resultbar").offsetTop - 60, behavior: "smooth" });
}
function flash(btn, t) { const o = btn.textContent; btn.textContent = t; setTimeout(() => (btn.textContent = o), 1200); }

// "Source and editions": the edition the digital text was made from (with scan links) and other editions to consult
function srcHtml(h) {
  if (!h.source_edition && !h.consult) return "";
  const lines = (t) => (t || "").split("\n").filter((l) => l.trim());
  const link = (l) => esc(l).replace(/(https?:\/\/[^\s<]+)/g, '<a href="$1" target="_blank" rel="noopener">link</a>');
  const list = (t) => "<ul>" + lines(t).map((l) => `<li>${link(l)}</li>`).join("") + "</ul>";
  const scans = lines(h.source_scan).map((u, i) => `<a href="${esc(u)}" target="_blank" rel="noopener">Source link ${i + 1}</a>`).join(" ");
  return `<details class="srcinfo"><summary>Source and editions</summary>
    ${h.source_edition ? `<h4>Digital text made from</h4>${list(h.source_edition)}${scans ? `<p>${scans}</p>` : ""}` : ""}
    ${h.consult ? `<h4>Editions to consult</h4>${list(h.consult)}` : ""}
  </details>`;
}

function hitHtml(h) {
  const trans = h.translation
    ? `<div class="trans"><span class="tl">Translation, ${esc(h.translation.reference)}${h.translation.label ? " · " + esc(h.translation.label.slice(0, 140)) : ""}</span>${esc(h.translation.text)}</div>` : "";
  const cite = h.citation + (h.urn ? "  (" + h.urn + ")" : "");
  const meta = [h.date, h.period && !h.date ? h.period : "", h.source].filter(Boolean).map(esc).join(" · ");
  return `<article class="hit">
    <header><span class="cit">${esc(h.citation)}</span><span class="badge">${esc(h.lang)}</span><span class="meta">${meta}</span></header>
    <p class="ctx lang-${esc(h.lang)}" lang="${langAttr(h.lang)}"${dirAttr(h.lang)}>${ctxHtml(h)}</p>
    ${trans}
    ${srcHtml(h)}
    <footer>
      <button class="ghost" data-read="${h.pid}" data-corpus="${esc(h.corpus_id)}">Read passage</button>
      <button class="ghost" data-copy="${esc(cite)}">Copy citation</button>
      ${h.scaife ? `<a href="${esc(h.scaife)}" target="_blank" rel="noopener">${esc(h.link_label || "Link")}</a>` : ""}
      ${h.logeion ? `<a href="${esc(h.logeion)}" target="_blank" rel="noopener">Logeion</a>` : ""}
      ${h.edition ? `<span class="meta" title="${esc(h.edition)}">${esc(h.edition.slice(0, 70))}${h.edition.length > 70 ? "…" : ""}</span>` : ""}
    </footer></article>`;
}

function renderPager(r, q) {
  const pg = $("pager");
  const pages = Math.ceil(r.total / q.limit);
  if (pages <= 1) { pg.hidden = true; return; }
  const cur = Math.floor(r.offset / q.limit);
  const parts = [];
  const add = (i, label) => parts.push(`<button data-p="${i}" class="${i === cur ? "cur" : ""}">${label ?? i + 1}</button>`);
  if (cur > 0) add(cur - 1, "◀");
  const lo = Math.max(0, cur - 3), hi = Math.min(pages - 1, cur + 3);
  if (lo > 0) { add(0); if (lo > 1) parts.push("<span>…</span>"); }
  for (let i = lo; i <= hi; i++) add(i);
  if (hi < pages - 1) { if (hi < pages - 2) parts.push("<span>…</span>"); add(pages - 1); }
  if (cur < pages - 1) add(cur + 1, "▶");
  pg.innerHTML = parts.join("");
  pg.hidden = false;
  pg.querySelectorAll("button").forEach((b) => b.addEventListener("click", () => runSearch(+b.dataset.p * q.limit)));
}

// ------------------------------------------------------------------ export
async function exportResults(format) {
  if (!lastQuery) return;
  const btn = $(format === "xlsx" ? "exp-xlsx" : "exp-csv");
  const old = btn.textContent;
  btn.disabled = true; btn.textContent = "Preparing …";
  try {
    const q = { ...lastQuery, offset: 0 };
    const r = await api("/api/export?format=" + format, q);
    const blob = await r.blob();
    const slug = q.q.replace(/[^\p{L}\p{N}]+/gu, "_").slice(0, 40) || "results";
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = `glsearch_${slug}.${format}`;
    document.body.appendChild(a); a.click(); a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 5000);
  } catch (e) {
    setStatus("Export failed: " + e.message, true);
  } finally {
    btn.disabled = false; btn.textContent = old;
  }
}
$("exp-xlsx").addEventListener("click", () => exportResults("xlsx"));
$("exp-csv").addEventListener("click", () => exportResults("csv"));

// ------------------------------------------------------------------ passage reader
let modalState = { corpus: "", pid: 0 };

// word by word pop-up with grammar and meaning
const WORD_RE = /(\p{L}(?:[\p{L}\p{M}]|[\[\]<>()⟦⟧\u00AD\u200B](?=[\p{L}\p{M}]))*['’ʼ᾽᾿]?)/u;
function wordSpans(text) {
  // split() with a capturing group puts the words at the odd positions
  return text.split(WORD_RE).map((s, i) => (i % 2 ? `<span class="w" tabindex="0">${esc(s)}</span>` : esc(s))).join("");
}
let tipWord = null, tipTimer = null;
function hideTip() {
  clearTimeout(tipTimer);
  tipWord = null;
  $("tip").hidden = true;
}
function placeTip(el) {
  const tip = $("tip"), r = el.getBoundingClientRect();
  tip.hidden = false;
  tip.style.left = Math.max(8, Math.min(r.left, window.innerWidth - tip.offsetWidth - 8)) + "px";
  const below = r.bottom + 6;
  tip.style.top = (below + tip.offsetHeight > window.innerHeight ? Math.max(8, r.top - tip.offsetHeight - 6) : below) + "px";
}
function showTip(el) {
  if (el === tipWord) return;
  hideTip();
  tipWord = el;
  tipTimer = setTimeout(async () => {
    let d;
    try { d = await apiJson(`/api/morph?word=${encodeURIComponent(el.textContent)}`); } catch (e) { return; }
    if (tipWord !== el) return; // the pointer has moved on
    $("tip").innerHTML = !d.installed ? "For grammar and meanings, install or update the lemma data (Sources tab)."
      : !d.entries.length ? "No information for this word."
      : d.entries.map((e) => `<div class="tentry"><b>${esc(e.lemma)}</b> ${esc(e.note)}${e.gloss ? `<div class="gloss">${esc(e.gloss)}</div>` : ""}${e.analyses.map((a) => `<div class="ana">${esc(a)}</div>`).join("")}</div>`).join("");
    placeTip(el);
  }, 250);
}
for (const type of ["mouseover", "focusin", "click"]) {
  $("m-body").addEventListener(type, (e) => (e.target.classList.contains("w") ? showTip(e.target) : hideTip()));
}
$("m-body").addEventListener("mouseleave", hideTip);
$("m-body").addEventListener("scroll", hideTip);
async function openPassage(corpus, pid) {
  hideTip();
  modalState = { corpus, pid };
  try {
    const d = await apiJson(`/api/passage?corpus=${encodeURIComponent(corpus)}&pid=${pid}&radius=6`);
    $("m-title").textContent = `${d.author}, ${d.title}`;
    $("m-meta").textContent = [d.date, d.edition, d.urn].filter(Boolean).join("  ·  ");
    $("m-body").innerHTML = d.passages.map((p) =>
      `<div class="pline${p.center ? " center" : ""}"><span class="ref">${esc(p.ref)}</span><span lang="${langAttr(p.lang)}"${dirAttr(p.lang)}>${isRtl(p.lang) ? esc(p.text) : wordSpans(p.text)}</span></div>`).join("") +
      (d.translations.length ? '<div class="mtrans">' + d.translations.map((t) => `<p><span class="tl">Translation ${esc(t.ref)}${t.label ? " · " + esc(t.label.slice(0, 100)) : ""}</span><br>${esc(t.text)}</p>`).join("") + "</div>" : "");
    $("m-prev").disabled = !d.first; $("m-next").disabled = !d.last;
    $("m-prev").onclick = () => openPassage(corpus, d.prev_pid);
    $("m-next").onclick = () => openPassage(corpus, d.next_pid);
    const sc = $("m-scaife");
    sc.hidden = !d.scaife; sc.href = d.scaife || "#"; sc.textContent = "Open in " + (d.link_label || "source");
    $("modal").hidden = false;
    const c = $("m-body").querySelector(".center");
    if (c) c.scrollIntoView({ block: "center" });
  } catch (e) { setStatus(e.message, true); }
}
$("m-close").addEventListener("click", () => { hideTip(); $("modal").hidden = true; });
$("modal").addEventListener("click", (e) => { if (e.target === $("modal")) { hideTip(); $("modal").hidden = true; } });
document.addEventListener("keydown", (e) => { if (e.key === "Escape") { hideTip(); $("modal").hidden = true; } });

// ------------------------------------------------------------------ sources
let status = null;
let pollTimer = null;
async function refreshStatus() {
  try { status = await apiJson("/api/status"); } catch (e) { return; }
  renderSources();
  renderCollections();
  $("datadir").textContent = status.data_dir;
  $("pdfnote").textContent = status.pdf_support ? "PDFs must contain real text (not scanned pictures); old non-Unicode Greek fonts often come out garbled." : "This build was compiled without PDF support.";
  const b = $("banner");
  if (status.loading) { b.hidden = false; b.textContent = "Loading your texts … searching will work in a moment."; setTimeout(refreshStatus, 1500); }
  else if (!status.sources.some((s) => s.installed)) {
    b.hidden = false;
    b.innerHTML = 'No texts installed yet. Open the <b>Sources</b> tab to download Perseus or First1KGreek, or add your own files.';
  } else b.hidden = true;
  if (status.busy) startPolling();
  fillAuthors();
}
async function fillAuthors() {
  try {
    const list = await apiJson("/api/authors");
    $("authorlist").innerHTML = list.map((a) => `<option value="${esc(a)}">`).join("");
  } catch (e) { /* ignore */ }
}
function renderCollections() {
  const inst = status.sources.filter((s) => s.installed);
  $("collections").innerHTML = inst.length > 1
    ? '<span class="muted">Collections:</span>' + inst.map((s) => `<label><input type="checkbox" value="${esc(s.id)}" checked> ${esc(s.name)}</label>`).join("") : "";
}
function renderSources() {
  const box = $("sourcelist");
  box.innerHTML = status.sources.map((s) => {
    const i = s.installed;
    const stat = i ? `<span class="ok">Installed</span> · ${i.docs.toLocaleString()} texts, ${i.words.toLocaleString()} words${i.translations ? `, ${i.translations} translations` : ""} · indexed ${esc(i.built)}` : '<span class="muted">Not installed</span>';
    const btns = s.kind === "builtin"
      ? `<button class="primary" data-install="${s.id}" ${status.busy ? "disabled" : ""}>${i ? "Update" : "Download &amp; index"}</button>` : "";
    const rm = i ? `<button class="danger" data-remove="${s.id}" ${status.busy ? "disabled" : ""}>Remove</button>` : "";
    return `<div class="card"><div class="cardhead"><div class="info"><div class="name">${esc(s.name)}</div>
      <div class="muted">${esc(s.description)}</div>
      <div class="muted"><small>Licence: ${esc(s.license)}${s.size_hint ? " · Download: " + esc(s.size_hint) : ""}</small></div>
      <div>${stat}</div></div><div>${btns} ${rm}</div></div></div>`;
  }).join("");
  box.querySelectorAll("[data-install]").forEach((b) => b.addEventListener("click", () => startJob("/api/install", { id: b.dataset.install })));
  box.querySelectorAll("[data-remove]").forEach((b) => b.addEventListener("click", async () => {
    if (!confirm("Remove this collection from your computer? You can download it again later.")) return;
    try { await apiJson("/api/remove", { id: b.dataset.remove }); } catch (e) { alert(e.message); }
    refreshStatus();
  }));
  const lb = $("lemmabox");
  lb.innerHTML = `<div class="cardhead"><div class="info"><div class="muted">Downloads the Universal Dependencies treebanks for Ancient Greek and Latin and MorphGNT (the Greek New Testament), about 1.6 million words in all (CC BY-SA / CC BY-NC-SA), plus the Perseus LSJ and Lewis & Short dictionaries (CC BY-SA). It makes the ‘All forms of the word’ search and the reader’s hover pop-up (grammar and meaning) possible. Forms that never occur in the treebanks are not covered.</div>
    <div>${status.lemmas ? '<span class="ok">Installed</span> · ' + esc(status.lemmas) : '<span class="muted">Not installed</span>'}</div></div>
    <div><button class="primary" id="lem-go" ${status.busy ? "disabled" : ""}>${status.lemmas ? "Update" : "Download"}</button> ${status.lemmas ? '<button class="danger" id="lem-rm">Remove</button>' : ""}</div></div>`;
  $("lem-go").addEventListener("click", () => startJob("/api/install-lemmas", {}));
  if ($("lem-rm")) $("lem-rm").addEventListener("click", async () => { await apiJson("/api/remove-lemmas", {}); refreshStatus(); });
}
async function startJob(url, body) {
  try { await apiJson(url, body); } catch (e) { alert(e.message); return; }
  $("progress").hidden = false;
  startPolling();
}
function startPolling() {
  if (pollTimer) return;
  pollTimer = setInterval(async () => {
    let p;
    try { p = await apiJson("/api/progress"); } catch (e) { return; }
    const box = $("progress");
    box.hidden = !(p.running || p.finished);
    box.querySelector(".ptitle").textContent = p.task + (p.running ? " …" : p.error ? " — failed" : " — finished");
    const fill = box.querySelector(".fill");
    if (p.total > 0) { fill.classList.remove("indet"); fill.style.width = Math.min(100, (100 * p.done) / p.total) + "%"; }
    else if (p.running) { fill.classList.add("indet"); fill.style.width = ""; }
    else { fill.classList.remove("indet"); fill.style.width = p.error ? "0" : "100%"; }
    box.querySelector(".pmsg").textContent = p.error ? p.error : p.message;
    box.querySelector(".pmsg").style.color = p.error ? "var(--err)" : "";
    box.querySelector(".pwarn").innerHTML = (p.warnings || []).map((w) => `<li>${esc(w)}</li>`).join("");
    if (!p.running) {
      clearInterval(pollTimer); pollTimer = null;
      await refreshStatus();
    }
  }, 700);
}
$("gh-go").addEventListener("click", () => {
  const repo = $("gh-repo").value.trim();
  if (!repo) return alert("Enter owner/repository.");
  startJob("/api/install-github", { repo, branch: $("gh-branch").value.trim() });
});
function localBody() {
  return {
    name: $("l-name").value.trim(), lang: $("l-lang").value, author: $("l-author").value.trim(), title: $("l-title").value.trim(),
    split: $("l-split").value, date_from: parseYear($("l-from").value), date_to: parseYear($("l-to").value),
  };
}
$("l-import").addEventListener("click", () => {
  const path = $("l-path").value.trim().replace(/^"|"$/g, "");
  if (!path) return alert("Enter the path of a folder or file.");
  startJob("/api/import-local", { ...localBody(), path });
});
$("l-upload").addEventListener("click", async () => {
  const files = [...$("l-files").files];
  if (!files.length) return alert("Choose one or more files first.");
  const batch = "b" + Date.now();
  $("progress").hidden = false;
  $("progress").querySelector(".ptitle").textContent = "Uploading files …";
  try {
    for (let i = 0; i < files.length; i++) {
      $("progress").querySelector(".pmsg").textContent = `Uploading ${files[i].name} (${i + 1} of ${files.length})`;
      await api(`/api/stage?batch=${batch}&name=${encodeURIComponent(files[i].name)}`, files[i]);
    }
  } catch (e) { return alert("Upload failed: " + e.message); }
  const body = localBody();
  if (!body.name) body.name = files.length === 1 ? files[0].name.replace(/\.[^.]+$/, "") : "My texts";
  startJob("/api/import-staged", { ...body, batch });
});

// ------------------------------------------------------------------ start
loadState();
buildKeyboard();
buildHebrewKeyboard();
updateMultiUi();
refreshStatus();
