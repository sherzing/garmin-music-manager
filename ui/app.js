// garmin-music-manager: the page. Plain JavaScript, no build step, no
// network beyond this app. Words come from docs/product/glossary.md.
'use strict';

// ---------- talking to the app ----------
// One function per call. Every change is a POST with a JSON body: the app
// refuses anything else (the guard against other web pages).
const api = {
  async get(path) {
    const r = await fetch(path, {cache: 'no-store'});
    if (!r.ok) throw new Error(`${path}: ${r.status}`);
    return r.json();
  },
  async post(path, body = {}) {
    const r = await fetch(path, {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)});
    const text = await r.text();
    const json = text ? JSON.parse(text) : null;
    if (!r.ok) throw new Error((json && json.error) || `${path}: ${r.status}`);
    return json;
  },
  status: () => api.get('/api/status'),
  watchFiles: () => api.get('/api/watch/files'),
  retryWatch: path => api.post(path || '/api/watch/retry'),
  library(f) {
    const p = new URLSearchParams({q: f.q, kind: f.kind, place: plugged() ? f.place : 'everything'});
    if (f.listening !== 'any') p.set('listening', f.listening);
    return api.get(`/api/library?${p}`);
  },
  rescan: () => api.post('/api/library/rescan'),
  album: id => api.get(`/api/library/album?id=${encodeURIComponent(id)}`),
};

// ---------- state ----------
const S = {
  status: null,     // the last /api/status
  watchFiles: null, // the last /api/watch/files
  filters: {q: '', kind: 'all', place: 'everything', listening: 'any'},
  units: [],        // the pick units the last listing gave
  notInLibrary: [], // files on the watch that match nothing in the library
  loaded: false,
  expanded: new Set(), // albums opened to their tracks; shows closed (see isOpen)
  albums: new Map(),   // album id -> its tracks, once fetched
  picks: new Set(),    // ids of picked albums, tracks, episodes and books
};
const plugged = () => !!(S.status && S.status.watch.state === 'plugged_in');

// ---------- small pieces ----------
const $ = id => document.getElementById(id);
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'}[c]));
/** Bytes as people read them: decimal units, like the watch. */
function size(bytes) {
  if (bytes < 1000) return `${bytes} B`;
  if (bytes < 1e6) return `${(bytes / 1e3).toFixed(1)} KB`;
  if (bytes < 1e9) return bytes < 1e7 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.round(bytes / 1e6)} MB`;
  return `${(bytes / 1e9).toFixed(1)} GB`;
}
const fileName = path => path.split('/').pop();
const KIND_LABEL = {music: 'Music', podcast: 'Podcasts', audiobook: 'Audiobooks'};
const WATCH_SVG = '<svg width="34" height="34" viewBox="0 0 34 34" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><rect x="8" y="8" width="18" height="18" rx="6"/><path d="M12 8l1.5-5h7L22 8M12 26l1.5 5h7l1.5-5M26 14h2M26 19h2"/><path d="M17 13v4l3 2"/></svg>';

// ---------- the watch pane ----------
const WATCH_STATE_LABEL = {
  looking: 'Looking for the watch', none: 'No watch', unplugged: 'No watch', held: 'Held by another program',
  not_answering: 'Not answering', failed: 'Failed',
};

function watchHead(w) {
  const plugged = w.state === 'plugged_in';
  const sub = plugged ? `on the cable${w.simulated ? ' · simulated' : ''}` : WATCH_STATE_LABEL[w.state] || w.state;
  return `<div class="head">${WATCH_SVG}<div><h1>${plugged ? esc(w.name) : 'Watch'}</h1><p>${esc(sub)}</p></div></div><hr class="sep">`;
}

function storage(w, files) {
  const audio = files ? ['music', 'podcast', 'audiobook'].flatMap(k => files[k] || []).reduce((n, f) => n + f.size, 0) : 0;
  const other = Math.max(0, w.used - audio);
  const pct = x => w.capacity ? `${(100 * x / w.capacity).toFixed(2)}%` : '0%';
  const kv = (name, bytes, cls) => `<div class="kv"><span>${name}</span><div class="bar"><i${cls ? ` class="${cls}"` : ''} style="width:${pct(bytes)}"></i></div><b>${size(bytes)}</b></div>`;
  return `<p class="label">Storage</p>${kv('Audio', audio)}${kv('Other', other, 'other')}${kv('Free', w.free)}
    <p class="note">${w.audio_files} of about 500 audio files · other is maps, apps and what streaming apps store</p>`;
}

function watchRow(f) {
  const by = f.kind === 'music' ? [f.artist, f.album] : [f.album || f.artist];
  const sub = by.filter(Boolean).map(esc).concat(f.in_library ? [] : ['not in the library']).join(' · ');
  return `<div class="row"><span class="nopick"><span class="t">${esc(f.title || fileName(f.path))}</span><span class="sub">${sub || '&nbsp;'}</span></span>
    <span class="meta">${size(f.size)}</span></div>`;
}

function watchProblem(w) {
  const tone = w.state === 'held' ? 'warn' : (w.state === 'failed' || w.state === 'not_answering') ? 'bad' : '';
  const checks = (w.checks || []).map(esc).join(' ');
  return `<div class="problem"><p class="msg ${tone}"><strong>${esc(w.message)}</strong>${checks ? ` ${checks}` : ''}</p>
    ${w.retry ? `<button class="btn" data-act="retry-watch" data-path="${esc(w.retry)}">Retry</button>` : ''}</div>`;
}

function renderWatch() {
  const w = S.status && S.status.watch;
  if (!w) return;
  let html = watchHead(w);
  if (w.state === 'plugged_in') {
    const files = S.watchFiles && S.watchFiles.state === 'plugged_in' ? S.watchFiles : null;
    html += storage(w, files);
    for (const kind of ['music', 'podcast', 'audiobook']) {
      const list = files ? files[kind] : [];
      html += `<hr class="sep"><p class="label">${KIND_LABEL[kind]} <span>· ${list.length}</span></p><div class="list wl">${list.map(watchRow).join('')}</div>`;
    }
  } else {
    html += watchProblem(w);
  }
  const pane = $('watch'), focused = document.activeElement && pane.contains(document.activeElement) ? document.activeElement.dataset.act : null;
  pane.innerHTML = html;
  if (focused) { const again = pane.querySelector(`[data-act="${focused}"]`); if (again) again.focus(); }
}

// ---------- the filters ----------
// Each group is a column of options; the current one has a check mark.
const FILTERS = [
  {group: 'kind', label: 'Kind', options: {all: 'All', music: 'Music', podcasts: 'Podcasts', audiobooks: 'Audiobooks'}},
  // Where things are means nothing without a watch.
  {group: 'place', label: 'Place', options: {everything: 'Everything', on_watch: 'On the watch', not_on_watch: 'Not on the watch'},
    off: () => !plugged()},
  // Music has no listening state: a listening filter hides it (the app
  // leaves it out), and with only music chosen the group is off.
  {group: 'listening', label: 'Listening', options: {any: 'Any', new: 'New', not_finished: 'Not finished', finished: 'Finished'},
    off: () => S.filters.kind === 'music'},
];

/** Draws the filter groups; the focus stays on the option that had it. */
function renderFilters() {
  const had = document.activeElement && document.activeElement.dataset.act === 'filter' ? document.activeElement.dataset : null;
  $('filters').innerHTML = FILTERS.map(f => `<div data-group="${f.group}"><p class="label">${f.label}</p>${
    Object.entries(f.options).map(([value, name]) =>
      `<button class="opt" data-act="filter" data-group="${f.group}" data-value="${value}" aria-pressed="${S.filters[f.group] === value}"${f.off && f.off() ? ' disabled' : ''}>${name}</button>`).join('')}</div>`).join('');
  if (had) { const again = $('filters').querySelector(`[data-group="${had.group}"] [data-value="${had.value}"]`); if (again) again.focus(); }
}

// ---------- the library list ----------
// The list is flattened into rows, and rows are drawn in chunks as they come
// near the viewport, so a library of thousands of units stays quick to
// search and filter: each change draws one chunk, not every row.
const CHUNK = 120;
let rows = [], drawn = 0;

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
const day = secs => new Date(secs * 1000).toLocaleDateString('en-GB', {day: 'numeric', month: 'short', year: 'numeric'});
const converts = (u, what) => u.needs_converting && u.on_watch !== 'yes' ? ` · <span class="tag">${esc(what)}, converts</span>` : '';
/** Shows are open unless closed; albums are closed unless opened. */
const isOpen = u => u.unit === 'show' ? !S.expanded.has(u.id) : S.expanded.has(u.id);

function buildRows() {
  const out = [];
  for (const u of S.units) {
    if (u.unit === 'album') {
      out.push({type: 'album', u});
      const tracks = isOpen(u) ? S.albums.get(u.id) : u.matching_tracks;
      if (tracks) for (const t of tracks) out.push({type: 'track', u: t, album: u, child: true});
    } else if (u.unit === 'track') {
      out.push({type: 'track', u});
    } else if (u.unit === 'show') {
      out.push({type: 'show', u});
      if (isOpen(u)) for (const e of u.episodes) out.push({type: 'episode', u: e, show: u, child: true});
    } else if (u.unit === 'book') {
      out.push({type: 'book', u});
    }
  }
  for (const f of S.notInLibrary) out.push({type: 'foreign', u: f});
  return out;
}

function where(placed, title) {
  if (placed === 'yes') return '<span class="where yes">on the watch</span>';
  if (placed === 'partly') return `<span class="where" title="${esc(title)}">partly</span>`;
  return '<span class="where"></span>';
}
const chip = listening => listening ? `<span class="chip ${listening}">${listening.replace('_', ' ')}</span>` : '<span class="chip none">music</span>';
const toggle = (r, what) => `<button class="chip" data-act="expand" data-id="${esc(r.u.id)}" aria-expanded="${isOpen(r.u)}" aria-label="${isOpen(r.u) ? 'Hide' : 'Show'} the ${what} of ${esc(r.u.name)}">${what} ${isOpen(r.u) ? '\u25BE' : '\u25B8'}</button>`;

function rowHtml(r) {
  const u = r.u;
  let title, sub, bytes = u.size, third, placed = u.on_watch, why = '';
  switch (r.type) {
    case 'album':
      title = u.name;
      sub = [u.artists_mixed ? 'various artists' : u.artist, plural(u.tracks, 'track', 'tracks')].filter(Boolean).map(esc).join(' · ') + converts(u, 'some');
      third = toggle(r, 'tracks');
      why = `${u.tracks_on_watch} of ${plural(u.tracks, 'track', 'tracks')} on the watch`;
      break;
    case 'track':
      title = u.title;
      sub = (r.child ? [u.number && `track ${u.number}`, u.artist] : [u.artist, 'single track']).filter(Boolean).map(esc).join(' · ');
      sub += converts(u, u.format);
      third = chip(null);
      break;
    case 'show': {
      const on = u.episodes.filter(e => e.on_watch === 'yes').length;
      title = u.name;
      sub = plural(u.episodes.length, 'episode', 'episodes');
      bytes = u.episodes.reduce((n, e) => n + e.size, 0);
      third = toggle(r, 'episodes');
      why = `${on} of ${plural(u.episodes.length, 'episode', 'episodes')} on the watch`;
      // From the episodes listed, which the filters and the search may narrow.
      placed = on === 0 ? 'no' : on === u.episodes.length ? 'yes' : 'partly';
      return `<div class="row showhead" role="listitem"><span class="nopick"><span class="t">${esc(title)}</span><span class="sub">${sub}</span></span>
        <span class="meta">${size(bytes)}</span>${third}${plugged() ? where(placed, why) : where('no')}</div>`;
    }
    case 'episode':
      title = u.title;
      sub = `${esc(r.show.name)} · ${day(u.modified)}${converts(u, u.format)}`;
      third = chip(u.listening);
      break;
    case 'book':
      title = u.title;
      sub = [u.authors_mixed ? 'various authors' : u.author, plural(u.files, 'file', 'files')].filter(Boolean).map(esc).join(' · ') + converts(u, 'some');
      third = chip(u.listening);
      why = `${u.files_on_watch} of ${plural(u.files, 'file', 'files')} on the watch`;
      break;
    case 'foreign':
      title = u.title || fileName(u.path);
      sub = [u.artist, 'not in the library'].filter(Boolean).map(esc).join(' · ');
      third = chip(null);
      placed = 'yes';
      break;
  }
  const inPickedAlbum = !!(r.album && S.picks.has(r.album.id));
  const locked = placed === 'yes' || inPickedAlbum;
  const picked = S.picks.has(u.id) || inPickedAlbum;
  return `<div class="row${r.child ? ' child' : ''}${picked ? ' picked' : ''}${locked ? ' onw' : ''}" role="listitem">
    <button class="pick" data-act="pick" data-id="${esc(u.id || '')}" aria-pressed="${picked}"${locked || r.type === 'foreign' ? ' disabled' : ''}>
    <span class="box"></span><span><span class="t">${esc(title)}</span><span class="sub">${sub || '&nbsp;'}</span></span></button>
    <span class="meta">${size(bytes)}</span>${third}${where(placed, why)}</div>`;
}

const filtering = () => S.filters.q.trim() || S.filters.kind !== 'all' || S.filters.place !== 'everything' || S.filters.listening !== 'any';
const unitCount = () => S.units.reduce((n, u) => n + (u.unit === 'show' ? u.episodes.length : 1), 0) + S.notInLibrary.length;

function drawMore(n) {
  const list = $('list');
  const next = rows.slice(drawn, drawn + n);
  if (!next.length) return;
  list.insertAdjacentHTML('beforeend', next.map(rowHtml).join(''));
  drawn += next.length;
}

/** Draws the list again from the rows; keeps at least as many rows drawn as before. */
function renderList() {
  const keep = Math.max(CHUNK, drawn);
  rows = buildRows();
  drawn = 0;
  const list = $('list');
  list.innerHTML = '';
  $('shown').innerHTML = `Library <span>· ${unitCount()} shown</span>`;
  if (!rows.length) {
    if (S.loaded) list.innerHTML = `<p class="empty">${filtering() ? 'Nothing matches. Clear a filter or the search.' : 'Nothing in the library.'}</p>`;
    return;
  }
  drawMore(keep);
  fillViewport();
}

/** Draws further chunks while the end of the list is near the viewport. */
function fillViewport() {
  const end = $('more');
  if (drawn < rows.length && end.getBoundingClientRect().top < innerHeight + 800) {
    drawMore(CHUNK);
    requestAnimationFrame(fillViewport);
  }
}

let listing = 0;
/**
 * Lists the library again with the current search and filters. `fresh`
 * says the library or the watch changed, so opened albums fetch their
 * tracks again (their on-the-watch marks may have changed).
 */
async function loadLibrary(fresh = false) {
  const mine = ++listing;
  const body = await api.library(S.filters);
  if (fresh) {
    const open = body.units.filter(u => u.unit === 'album' && S.expanded.has(u.id));
    const tracks = await Promise.all(open.map(u => api.album(u.id).then(a => a.tracks, () => null)));
    S.albums.clear();
    open.forEach((u, i) => tracks[i] && S.albums.set(u.id, tracks[i]));
  }
  if (mine !== listing) return; // a newer listing is on its way
  S.units = body.units;
  S.notInLibrary = body.not_in_library;
  S.loaded = true;
  renderList();
}

// ---------- the copy tray ----------
// Sticky at the foot of the library. This part shows what is picked; the
// plan (size, free space after), Copy, progress and Retry come with part two
// and are drawn here too.
function renderTray() {
  const n = S.picks.size;
  let line = '';
  if (!plugged()) line = 'Plug in the watch to copy.';
  else if (!n) line = 'Nothing picked yet.';
  $('tray').innerHTML = `<div class="trayline"><span class="msg" aria-live="polite"><strong>${n} picked</strong>${line ? `<br>${line}` : ''}</span>
    <button class="btn" data-act="copy" disabled>Copy to the watch</button></div>`;
}

/** Picks or unpicks one unit, and shows it on its row and in the tray. */
function togglePick(id) {
  S.picks.has(id) ? S.picks.delete(id) : S.picks.add(id);
  if (S.units.some(u => u.id === id && u.unit === 'album')) {
    // Its tracks follow the album: draw the list again.
    renderList();
    refocus(`[data-act="pick"][data-id="${CSS.escape(id)}"]`);
  } else {
    const on = S.picks.has(id);
    for (const b of $('list').querySelectorAll(`[data-act="pick"][data-id="${CSS.escape(id)}"]`)) {
      b.setAttribute('aria-pressed', on);
      b.closest('.row').classList.toggle('picked', on);
    }
  }
  renderTray();
}

// ---------- the lines above the library ----------
// The dotfile missing, a folder not reachable, a scan under way: each is
// one plain line.
const allFolders = st => ['music', 'podcasts', 'audiobooks'].flatMap(k => st.library[k]);

function renderLibNotes() {
  const st = S.status;
  let html = '';
  if (!st.config.found && st.config.note) {
    const [first, ...rest] = st.config.note.split('. ');
    html += `<div class="problem"><p class="msg"><strong>${esc(first)}.</strong> ${esc(rest.join('. '))}</p></div>`;
  }
  const lost = allFolders(st).filter(f => f.reachable === false);
  if (lost.length) {
    html += `<div class="problem">${lost.map(f =>
      `<p class="msg bad"><strong>Library folder not found</strong> at ${esc(f.path)}. Is the share mounted?</p>`).join('')}
      <button class="btn" data-act="rescan">Retry</button></div>`;
  }
  const scan = st.scan;
  if (scan.running) {
    const pct = scan.files_found ? Math.min(100, 100 * scan.files_read / scan.files_found) : 0;
    html += `<div class="scanning"><p class="note">Reading the library: ${scan.files_read.toLocaleString('en')} of ${scan.files_found.toLocaleString('en')} files</p>
      <div class="bar"><i class="add" style="width:${pct.toFixed(1)}%"></i></div></div>`;
  }
  const notes = $('libnotes');
  if (notes.innerHTML === html) return;
  const hadFocus = notes.contains(document.activeElement) && document.activeElement.dataset.act;
  notes.innerHTML = html;
  if (hadFocus) { const again = notes.querySelector(`[data-act="${hadFocus}"]`); if (again) again.focus(); }
}

// ---------- following the app ----------
// The page asks for the status every second. The watch pane and the list
// are drawn again only when what they show has changed. While a scan runs
// the list is listed again at most every 3 s, so it grows as the scan
// publishes.
const POLL_MS = 1000;
const SCAN_RELIST_MS = 3000;
let watchKey = '', libraryKey = '', lastScanRelist = 0;

async function onStatus(status) {
  S.status = status;
  renderLibNotes();
  let relist = false;
  const wkey = JSON.stringify(status.watch);
  if (wkey !== watchKey) {
    S.watchFiles = status.watch.state === 'plugged_in' ? await api.watchFiles() : null;
    watchKey = wkey; // only once its files are here, so a failed fetch is tried again
    renderWatch();
    renderFilters();
    renderTray();
    relist = true;
  }
  const scan = status.scan;
  const lkey = JSON.stringify([scan.running, scan.scans_finished, allFolders(status).map(f => f.reachable)]);
  if (lkey !== libraryKey) { libraryKey = lkey; relist = true; }
  if (scan.running && scan.files_read && Date.now() - lastScanRelist > SCAN_RELIST_MS) relist = true;
  if (relist || !S.loaded) {
    if (scan.running) lastScanRelist = Date.now();
    await loadLibrary(true);
  }
}

async function poll() {
  try { await onStatus(await api.status()); } catch (_) { /* the app may be restarting: try again */ }
  setTimeout(poll, POLL_MS);
}

// ---------- what the user does ----------
const actions = {
  pick: b => togglePick(b.dataset.id),
  filter(b) {
    S.filters[b.dataset.group] = b.dataset.value;
    if (S.filters.kind === 'music') S.filters.listening = 'any';
    renderFilters();
    return loadLibrary();
  },
  'retry-watch': b => api.retryWatch(b.dataset.path),
  rescan: () => api.rescan(),
  async expand(b) {
    const id = b.dataset.id, unit = S.units.find(u => u.id === id);
    if (!unit) return;
    if (unit.unit === 'album' && !isOpen(unit) && !S.albums.has(id)) S.albums.set(id, (await api.album(id)).tracks);
    S.expanded.has(id) ? S.expanded.delete(id) : S.expanded.add(id);
    renderList();
    refocus(`[data-act="expand"][data-id="${CSS.escape(id)}"]`);
  },
};

/** Puts the focus back on a control the list drew again. */
function refocus(selector) {
  const again = $('list').querySelector(selector);
  if (again) again.focus({preventScroll: true});
}

document.addEventListener('click', e => {
  const b = e.target.closest('[data-act]');
  if (!b || b.disabled) return;
  const act = actions[b.dataset.act];
  if (act) Promise.resolve(act(b, e)).catch(() => {});
});

// The search follows typing, lightly debounced so a fast typist sends one
// listing, not one per key.
const SEARCH_DEBOUNCE_MS = 120;
let searchTimer = 0;
function search(q) {
  S.filters.q = q;
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => loadLibrary().catch(() => {}), SEARCH_DEBOUNCE_MS);
}
$('q').addEventListener('input', e => search(e.target.value));
$('q').addEventListener('keydown', e => {
  if (e.key !== 'Escape') return;
  e.preventDefault();
  if (e.target.value) { e.target.value = ''; search(''); } else e.target.blur();
});

renderFilters();
renderTray();
// "/" jumps to the search from anywhere but a text field.
document.addEventListener('keydown', e => {
  if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.target.matches('input, textarea, select, [contenteditable]')) return;
  e.preventDefault();
  $('q').focus();
  $('q').select();
});

addEventListener('scroll', () => requestAnimationFrame(fillViewport), {passive: true});
addEventListener('resize', () => requestAnimationFrame(fillViewport));
poll();
