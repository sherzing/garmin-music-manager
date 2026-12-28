// garmin-music-manager: the page. Plain JavaScript, no build step, no
// network beyond this app. Words come from docs/product/glossary.md.
'use strict';

// ---------- the build of this page ----------
// The app names the page's files with the build they belong to
// (`/app.js?v=<build>`) and gives its own build in the status. A page whose
// build differs is older than the app: with nothing ticked it reloads
// itself, once per build; else it says so and offers Reload.
const SCRIPT_BUILD = new URL(document.currentScript.src).searchParams.get('v');
const RELOADED_KEY = 'gmm-reloaded-for';

/** The build this tab last reloaded for; `undefined` when the session
 * storage cannot be used, which counts as reloaded already. */
function reloadedFor() {
  try { return sessionStorage.getItem(RELOADED_KEY); } catch (_) { return undefined; }
}

/** Remembers that this tab reloads for `build`; false when it cannot. */
function rememberReload(build) {
  try { sessionStorage.setItem(RELOADED_KEY, build); return true; } catch (_) { return false; }
}

/** Whether to reload for the app's newer `build` without asking: nothing
 * ticked, and not reloaded for it before. */
function reloadsByItself(build) {
  if (ticked()) return false;
  const done = reloadedFor();
  return done !== undefined && done !== build && rememberReload(build);
}

// ---------- talking to the app ----------
// One function per call. Every change is a POST with a JSON body: the app
// refuses anything else (the guard against other web pages).
const api = {
  async get(path) {
    const r = await fetch(path, {cache: 'no-store'});
    if (!r.ok) {
      const text = await r.text();
      let json = null;
      try { json = JSON.parse(text); } catch (_) { /* not JSON: the text is the error */ }
      throw new Error((json && json.error) || text.trim() || `${path}: ${r.status}`);
    }
    return r.json();
  },
  async post(path, body = {}) {
    const r = await fetch(path, {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(body)});
    const text = await r.text();
    let json = null;
    try { json = text ? JSON.parse(text) : null; } catch (_) { /* not JSON: the text is the error */ }
    if (!r.ok) throw new Error((json && json.error) || text.trim() || `${path}: ${r.status}`);
    return json;
  },
  status: () => api.get('/api/status'),
  watchFiles: () => api.get('/api/watch/files'),
  retryWatch: path => api.post(path || '/api/watch/retry'),
  wakeWatch: path => api.post(path || '/api/watch/wake'),
  library(f) {
    const p = new URLSearchParams({q: f.q, kind: f.kind, place: plugged() ? f.place : 'everything'});
    if (f.listening !== 'any') p.set('listening', f.listening);
    return api.get(`/api/library?${p}`);
  },
  /** Every episode and book that is finished and on the watch, whatever
   * the filters show. */
  finishedOnWatch: () => api.get(`/api/library?${new URLSearchParams({q: '', kind: 'all', place: 'on_watch', listening: 'finished'})}`),
  rescan: () => api.post('/api/library/rescan'),
  album: id => api.get(`/api/library/album?id=${encodeURIComponent(id)}`),
  playlist: id => api.get(`/api/library/playlist?id=${encodeURIComponent(id)}`),
  plan: ids => api.post('/api/copy/plan', {ids}),
  startCopy: ids => api.post('/api/copy', {ids}),
  copyNow: () => api.get('/api/copy'),
  cancelCopy: () => api.post('/api/copy/cancel'),
  retryCopy: () => api.post('/api/copy/retry'),
  step: id => api.post('/api/listening/step', {id}),
  setListening: (ids, listening) => api.post('/api/listening/set', {ids, listening}),
  removalPlan: picks => api.post('/api/remove/plan', picks),
  startRemoval: (picks, key) => api.post('/api/remove', {...picks, key}),
  removalNow: () => api.get('/api/remove'),
  cancelRemoval: () => api.post('/api/remove/cancel'),
  folders: () => api.get('/api/folders'),
  chooseFolder: start => api.post('/api/folders/choose', {start}),
  /** Saves the folders: the status and the body, also when refused. */
  async saveFolders(folders) {
    const r = await fetch('/api/folders', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: JSON.stringify(folders)});
    const text = await r.text();
    let json = null;
    try { json = text ? JSON.parse(text) : null; } catch (_) { /* not JSON: the text is the error */ }
    return {ok: r.ok, json, error: (json && json.error) || text.trim() || `/api/folders: ${r.status}`};
  },
};

// ---------- state ----------
const S = {
  status: null,     // the last /api/status
  newBuild: null,   // the app's build when it is not this page's
  watchFiles: null, // the last /api/watch/files
  filters: {q: '', kind: 'all', place: 'everything', listening: 'any'},
  units: [],        // the pick units the last listing gave
  notInLibrary: [], // files on the watch that match nothing in the library
  loaded: false,
  expanded: new Set(), // albums opened to their tracks; shows closed (see isOpen)
  albums: new Map(),   // album id -> its tracks, once fetched
  playlists: new Map(), // playlist id -> its entries, once fetched
  picks: new Set(),    // ids of picked albums, tracks, episodes, books and playlists
  watchPicks: new Set(), // watch paths ticked in the watch pane: files not in the library, and lists
  onlyCopies: false,   // the tick of "The watch holds the only copy": off at first
  plan: null,          // the last /api/copy/plan, for the picks in planFor
  planFor: '',
  planError: '',
  copy: null,          // the copy the tray shows (the last /api/copy), until Close
  cancelling: false,
  removalPlan: null,   // the last /api/remove/plan, for the picks in removalPlanFor
  removalPlanFor: '',
  removalPlanError: '',
  confirming: '',      // the second press is offered for this plan key and these picks
  removalNote: '',     // "The watch changed. Look again.", until the next press or tick
  removal: null,       // the removal the tray shows (the last /api/remove), until Close
  stopping: false,
  problems: new Map(), // what failed -> the error's text: one line each
  folds: new Map(),    // kind -> whether its watch section is open, once the user chose
  watchOpen: new Set(), // the watch pane's groups opened to their files, as groupKey gives
  folders: null,       // the last /api/folders
  screen: null,        // the folders screen while it shows (see openScreen)
};
const plugged = () => !!(S.status && S.status.watch.state === 'plugged_in');
/** Whether anything is ticked: in the library or in the watch pane. */
const ticked = () => S.picks.size + S.watchPicks.size > 0;
/** Whether the kind chosen has a listening state: music and playlists have none. */
const hasListening = () => S.filters.kind !== 'music' && S.filters.kind !== 'playlists';

// ---------- small pieces ----------
const $ = id => document.getElementById(id);
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({'&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;'}[c]));
/** Bytes as people read them: decimal units, like the watch and the plan. */
function size(bytes) {
  if (bytes < 1000) return `${bytes} B`;
  if (bytes < 1e6) return `${(bytes / 1e3).toFixed(1)} kB`;
  if (bytes < 1e9) return bytes < 1e7 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.round(bytes / 1e6)} MB`;
  return `${(bytes / 1e9).toFixed(1)} GB`;
}
const fileName = path => path.split('/').pop();

/**
 * Puts `html` into `el`, but only when it differs from what was put there
 * last: a control whose content did not change is never replaced, so a
 * click on it always lands. The focus stays on the control with the same
 * data-act (and data-id).
 */
function draw(el, html) {
  if (el._drawn === html) return false;
  const a = document.activeElement;
  const had = a && el.contains(a) && a.dataset.act ? {act: a.dataset.act, id: a.dataset.id, value: a.dataset.value} : null;
  el.innerHTML = html;
  el._drawn = html;
  if (had) {
    let selector = `[data-act="${had.act}"]`;
    if (had.id !== undefined) selector += `[data-id="${CSS.escape(had.id)}"]`;
    if (had.value !== undefined) selector += `[data-value="${CSS.escape(had.value)}"]`;
    const again = el.querySelector(selector);
    if (again) again.focus({preventScroll: true});
  }
  return true;
}
const KIND_LABEL = {music: 'Music', podcast: 'Podcasts', audiobook: 'Audiobooks'};
const WATCH_SVG = '<svg width="34" height="34" viewBox="0 0 34 34" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><rect x="8" y="8" width="18" height="18" rx="6"/><path d="M12 8l1.5-5h7L22 8M12 26l1.5 5h7l1.5-5M26 14h2M26 19h2"/><path d="M17 13v4l3 2"/></svg>';

// ---------- the watch pane ----------
const WATCH_STATE_LABEL = {
  looking: 'Looking for the watch', none: 'No watch', unplugged: 'No watch', held: 'Held by another program',
  not_answering: 'Not answering', failed: 'Failed', not_offering: 'Not offering its storage',
};

// A full watch holds hundreds of files: a kind with more than this many
// rows (groups and files alone) is folded to its count until opened. A
// section the user opened or folded stays so.
const FOLD_OVER = 30;
const KIND_WORDS = {music: ['track', 'tracks'], podcast: ['episode', 'episodes'], audiobook: ['file', 'files']};

function watchHead(w) {
  const plugged = w.state === 'plugged_in';
  const sub = plugged ? `on the cable${w.simulated ? ' · simulated' : ''}`
    : w.waiting ? 'Waiting for the watch' : WATCH_STATE_LABEL[w.state] || w.state;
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

/** One line naming the folders the watch refused to list; nothing when it
 * listed them all. What is in them is not in the pane. */
function unreadable(w) {
  const folders = w.unreadable_folders || [];
  if (!folders.length) return '';
  const n = folders.length === 1 ? '1 folder' : `${folders.length} folders`;
  return `<p class="msg warn"><strong>${n} on the watch could not be read: ${folders.map(esc).join(', ')}</strong></p>`;
}

/** A tick in the watch pane, by watch path (spec RV4): kept apart from
 * the library's ticks. `text` is the row's title and line. */
function watchTick(path, text) {
  const picked = S.watchPicks.has(path);
  return `<button class="pick" data-act="pick-watch" data-id="${esc(path)}" aria-pressed="${picked}"${busy() ? ' disabled' : ''}>
    <span class="box"></span><span>${text}</span></button>`;
}

function watchRow(f) {
  const by = f.kind === 'music' ? [f.artist, f.album] : [f.album || f.artist];
  const sub = by.filter(Boolean).map(esc).concat(f.in_library ? [] : ['not in the library']).join(' · ');
  const text = `<span class="t">${esc(f.title || fileName(f.path))}</span><span class="sub">${sub || '&nbsp;'}</span>`;
  // Every file has a tick here, by its watch path (spec RV4, D-94): also
  // one in the library that has no row in the list, such as a playlist's
  // track outside the music folders. Ticked here and in the list, it goes once.
  return `<div class="row${S.watchPicks.has(f.path) ? ' picked' : ''}${busy() ? ' onw' : ''}">${watchTick(f.path, text)}<span class="meta">${size(f.size)}</span></div>`;
}

const folderOf = path => path.slice(0, path.lastIndexOf('/'));
const groupKey = (kind, folder) => `${kind}:${folder}`;

/** The rows of a kind's section, in the order of `files`: a group of the
 * files of one folder below the kind's folder, where its first file stands,
 * when the folder holds 2 or more; every other file on its own. The plan of
 * a removal folds a watch folder ticked whole by the same rule
 * (`watch_folder` and `fold_watch_folders` in `src/remove.rs`): a change to
 * one is made to both. */
function watchRows(files) {
  const count = new Map();
  for (const f of files) count.set(folderOf(f.path), (count.get(folderOf(f.path)) || 0) + 1);
  const groups = new Map();
  const rows = [];
  for (const f of files) {
    const folder = folderOf(f.path);
    if (folder.split('/').length < 2 || count.get(folder) < 2) rows.push({file: f});
    else if (groups.has(folder)) groups.get(folder).files.push(f);
    else { const g = {folder, files: [f]}; groups.set(folder, g); rows.push(g); }
  }
  return rows;
}

/** The value of tag `key` when all of `files` carry the same non-empty one. */
function shared(files, key) {
  const v = files[0][key];
  return v && files.every(f => f[key] === v) ? v : '';
}

/** A group's row: its title, artist, count and size, opening to its files.
 * The plan of a removal names a watch folder ticked whole by the same title
 * (`folder_name` in `src/remove.rs`). */
function watchGroupRow(kind, g) {
  const title = shared(g.files, 'album') || fileName(g.folder);
  const artist = shared(g.files, 'artist');
  const artists = new Set(g.files.map(f => f.artist).filter(Boolean));
  const away = g.files.filter(f => !f.in_library).length;
  const n = g.files.length;
  const ticks = g.files.filter(f => S.watchPicks.has(f.path)).length;
  const by = artist && artist !== title ? artist : artists.size > 1 ? 'Various artists' : '';
  // The line may wrap, but only between its parts: each is kept whole.
  const sub = (ticks && ticks < n ? [`${ticks} of ${plural(n, ...KIND_WORDS[kind])} ticked`]
    : [by, plural(n, ...KIND_WORDS[kind]), away === n ? 'not in the library' : away ? `${away} not in the library` : ''])
    .filter(Boolean).map((part, i, parts) => `<span class="part">${esc(part)}${i < parts.length - 1 ? ' ·' : ''}</span>`).join(' ');
  const open = S.watchOpen.has(groupKey(kind, g.folder));
  const state = ticks === n ? 'true' : ticks ? 'mixed' : 'false';
  const row = `<div class="row group${ticks === n ? ' picked' : ticks ? ' some' : ''}${busy() ? ' onw' : ''}">
    <span class="gpick"><button class="tick" data-act="pick-watch-group" data-id="${esc(g.folder)}" aria-pressed="${state}"
      aria-label="Tick all of ${esc(title)}"${busy() ? ' disabled' : ''}><span class="box"></span></button><button class="name" data-act="open-watch-group" data-id="${esc(g.folder)}" aria-expanded="${open}">
    <span class="tl"><span class="t">${esc(title)}</span><span class="mark">${open ? '▾' : '▸'}</span></span><span class="sub">${sub}</span></button></span>
    <span class="meta">${size(g.files.reduce((s, f) => s + f.size, 0))}</span></div>`;
  return open ? row + g.files.map(f => watchChildRow(f, artists.size > 1, away < n)).join('') : row;
}

/** A file of an opened group. Its second line says only what the group's
 * row does not: its artist among various, or that it alone is not in the
 * library. */
function watchChildRow(f, various, someIn) {
  const sub = [various ? f.artist : '', !f.in_library && someIn ? 'not in the library' : ''].filter(Boolean).map(esc).join(' · ');
  const text = `<span class="t">${esc(f.title || fileName(f.path))}</span>${sub ? `<span class="sub">${sub}</span>` : ''}`;
  return `<div class="row child${S.watchPicks.has(f.path) ? ' picked' : ''}${busy() ? ' onw' : ''}">${watchTick(f.path, text)}<span class="meta">${size(f.size)}</span></div>`;
}

/** A playlist on the watch: its name and number of tracks, and whether
 * another tool put it there. */
function watchListRow(l) {
  const sub = (l.readable ? [plural(l.tracks, 'track', 'tracks')] : ['cannot be read'])
    .concat(l.ours ? [] : ['not put there by this tool']).join(' · ');
  return `<div class="row wlist${S.watchPicks.has(l.path) ? ' picked' : ''}${busy() ? ' onw' : ''}">${watchTick(l.path, `<span class="t">${esc(l.name)}</span><span class="sub">${esc(sub)}</span>`)}</div>`;
}

function watchProblem(w) {
  const tone = (w.state === 'held' || w.state === 'not_offering') ? 'warn' : (w.state === 'failed' || w.state === 'not_answering') ? 'bad' : '';
  // The things to check, each on a line of its own.
  const checks = (w.checks || []).map(c => `<li>${esc(c)}</li>`).join('');
  // A watch just plugged in that has not offered its storage yet: one calm
  // line, nothing to do.
  if (w.waiting) return `<div class="problem"><p class="msg"><strong>${esc(w.waiting)}</strong></p></div>`;
  return `<div class="problem"><p class="msg ${tone}"><strong>${esc(w.message)}</strong></p>${checks ? `<ul class="checks">${checks}</ul>` : ''}
    ${w.wake_failed ? `<p class="msg warn"><strong>${esc(w.wake_failed)}</strong></p>` : ''}
    ${w.retry ? `<button class="btn" data-act="retry-watch" data-path="${esc(w.retry)}">Retry</button>` : ''}
    ${w.wake ? `<button class="btn" data-act="wake-watch" data-path="${esc(w.wake)}">Wake the watch</button>` : ''}
    ${w.waking ? `<p class="note">${esc(w.waking)}</p>` : ''}</div>`;
}

function renderWatch() {
  const w = S.status && S.status.watch;
  if (!w) return;
  let html = watchHead(w);
  if (w.state === 'plugged_in') {
    const files = S.watchFiles && S.watchFiles.state === 'plugged_in' ? S.watchFiles : null;
    html += storage(w, files) + unreadable(w);
    for (const kind of ['music', 'podcast', 'audiobook']) {
      const list = files ? files[kind] : [];
      const rows = watchRows(list);
      const open = S.folds.has(kind) ? S.folds.get(kind) : rows.length <= FOLD_OVER;
      html += `<hr class="sep"><details data-kind="${kind}"${open ? ' open' : ''}>
        <summary class="label" data-act="fold" data-value="${kind}">${KIND_LABEL[kind]} <span>· ${list.length}</span></summary>
        <div class="list wl">${rows.map(r => r.file ? watchRow(r.file) : watchGroupRow(kind, r)).join('')}</div></details>`;
    }
    const lists = files ? files.playlists || [] : [];
    const open = S.folds.has('playlists') ? S.folds.get('playlists') : lists.length <= FOLD_OVER;
    html += `<hr class="sep"><details data-kind="playlists"${open ? ' open' : ''}>
      <summary class="label" data-act="fold" data-value="playlists">Playlists <span>· ${lists.length}</span></summary>
      <div class="list wl">${lists.map(watchListRow).join('')}</div></details>`;
  } else {
    html += watchProblem(w);
  }
  draw($('watch'), html);
}

// ---------- the filters ----------
// Each group is a column of options; the current one has a check mark.
const FILTERS = [
  {group: 'kind', label: 'Kind', options: {all: 'All', music: 'Music', podcasts: 'Podcasts', audiobooks: 'Audiobooks', playlists: 'Playlists'}},
  // Where things are means nothing without a watch.
  {group: 'place', label: 'Place', options: {everything: 'Everything', on_watch: 'On the watch', not_on_watch: 'Not on the watch'},
    off: () => !plugged()},
  // Music and playlists have no listening state: a listening filter hides
  // them (the app leaves them out), and with only those chosen the group is off.
  {group: 'listening', label: 'Listening', options: {any: 'Any', new: 'New', not_finished: 'Not finished', finished: 'Finished'},
    off: () => !hasListening()},
];

/** Draws the filter groups, each only when its options changed; the focus
 * stays on the option that had it. */
function renderFilters() {
  const box = $('filters');
  if (!box.children.length) box.innerHTML = FILTERS.map(f => `<div data-group="${f.group}"></div>`).join('');
  for (const f of FILTERS) {
    draw(box.querySelector(`[data-group="${f.group}"]`), `<p class="label">${f.label}</p>${
      Object.entries(f.options).map(([value, name]) =>
        `<button class="opt" data-act="filter" data-group="${f.group}" data-value="${value}" aria-pressed="${S.filters[f.group] === value}"${f.off && f.off() ? ' disabled' : ''}>${name}</button>`).join('')}${
      // Ticks what is done with, for removing it (spec RV3); not a filter.
      f.group === 'listening' ? `<button class="opt pickall" data-act="pick-finished"${!plugged() || busy() ? ' disabled' : ''}>Pick all finished on the watch</button>` : ''}`);
  }
}

// ---------- the library list ----------
// The list is flattened into rows, and rows are drawn in chunks as they come
// near the viewport, so a library of thousands of units stays quick to
// search and filter: each change draws one chunk, not every row.
const CHUNK = 120;
let rows = [], drawn = 0;

const plural = (n, one, many) => `${n} ${n === 1 ? one : many}`;
const day = secs => new Date(secs * 1000).toLocaleDateString('en-GB', {day: 'numeric', month: 'short', year: 'numeric'});
/** Whether files the watch cannot play can be converted: without ffmpeg they are not copied. */
const canConvert = () => !S.status || S.status.convert.available;
/** The converting label of a row: `format` for one file ("flac, converts"), none for an album or a book. */
const converts = (u, format) => !u.needs_converting || u.on_watch === 'yes' ? ''
  : canConvert() ? ` · <span class="tag">${format ? `${esc(format)}, converts` : 'converts first'}</span>`
  : ` · <span class="tag bad" title="${esc(S.status.convert.note || '')}">${format ? `${esc(format)}, ` : ''}needs converting: not copied</span>`;
/** Shows are open unless closed; albums are closed unless opened. */
const isOpen = u => u.unit === 'show' ? !S.expanded.has(u.id) : S.expanded.has(u.id);

function buildRows() {
  const out = [];
  for (const u of S.units) {
    if (u.unit === 'playlist') {
      out.push({type: 'playlist', u});
      const entries = isOpen(u) && S.playlists.get(u.id);
      if (entries) for (const e of entries) out.push({type: 'entry', u: e, playlist: u, child: true});
    } else if (u.unit === 'album') {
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
/** The listening state of an episode or book: one click steps it to the next. */
const stepChip = u => `<button class="chip ${u.listening}" data-act="step" data-id="${esc(u.id)}" title="Click for the next state: new, started, finished">${u.listening}</button>`;
const toggle = (r, what) => `<button class="chip" data-act="expand" data-id="${esc(r.u.id)}" aria-expanded="${isOpen(r.u)}" aria-label="${isOpen(r.u) ? 'Hide' : 'Show'} the ${what} of ${esc(r.u.name)}">${what} ${isOpen(r.u) ? '\u25BE' : '\u25B8'}</button>`;

function rowHtml(r) {
  const u = r.u;
  let title, sub, bytes = u.size, third, placed = u.on_watch, why = '', mark = null;
  switch (r.type) {
    case 'playlist':
      title = u.name;
      sub = u.readable ? playlistCounts(u) : '<span class="tag bad">cannot be read</span>';
      // The warning in full is in its title and in the plan.
      if (u.warning) sub += ` · <span class="tag" title="${esc(u.warning)}">over 200 tracks</span>`;
      bytes = null;
      third = u.readable ? toggle(r, 'entries') : '';
      mark = playlistMark(u);
      break;
    case 'entry':
      return entryHtml(u);
    case 'album':
      title = u.name;
      sub = [u.artists_mixed ? 'various artists' : u.artist, plural(u.tracks, 'track', 'tracks')].filter(Boolean).map(esc).join(' · ') + converts(u);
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
      third = stepChip(u);
      break;
    case 'book':
      title = u.title;
      sub = [u.authors_mixed ? 'various authors' : u.author, plural(u.files, 'file', 'files')].filter(Boolean).map(esc).join(' · ') + converts(u);
      third = stepChip(u);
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
  // What is on the watch is ticked too, for removing it (spec RV1).
  const locked = inPickedAlbum || busy();
  // A file on the watch that is not in the library is ticked by its watch
  // path, as in the watch pane: the same tick.
  const foreign = r.type === 'foreign';
  const picked = foreign ? S.watchPicks.has(u.path) : S.picks.has(u.id) || inPickedAlbum;
  return `<div class="row${r.child ? ' child' : ''}${picked ? ' picked' : ''}${locked ? ' onw' : ''}" role="listitem">
    <button class="pick" data-act="${foreign ? 'pick-watch' : 'pick'}" data-id="${esc((foreign ? u.path : u.id) || '')}" aria-pressed="${picked}"${locked ? ' disabled' : ''}>
    <span class="box"></span><span><span class="t">${esc(title)}</span><span class="sub">${sub || '&nbsp;'}</span></span></button>
    <span class="meta">${bytes == null ? '' : size(bytes)}</span>${third || '<span></span>'}${mark ?? where(placed, why)}</div>`;
}

/** What the watch's playlist is: its list there as it is now, its list
 * there but changed since, a list of its name another tool put there, or
 * nothing. Never `partly`: the row's line says how many tracks are there. */
function playlistMark(u) {
  if (!plugged()) return where('no');
  if (u.list === 'on_watch') return where('yes');
  if (u.list === 'changed') return '<span class="where" title="The playlist changed since its list was put on the watch.">changed</span>';
  if (u.list === 'name_taken') return '<span class="where warn" title="A playlist of this name is on the watch and was not put there by this tool.">name taken</span>';
  // Its line already says how many of its tracks are there.
  return where('no');
}

const LEFT_OUT_WHY = {podcast: 'a podcast episode, not music', audiobook: 'an audiobook, not music'};

/** One entry of an opened playlist, in its order: a track (on the watch or
 * not), left out (with why) or not found (the path as written). Entries are
 * not picked one by one: the playlist is. */
function entryHtml(e) {
  let title, sub, bytes = '', placed = 'no';
  if (e.entry === 'track') {
    title = e.title;
    placed = e.on_watch;
    sub = [e.artist, e.album].filter(Boolean).map(esc).concat(placed === 'yes' ? [] : ['not on the watch']).join(' · ') + converts(e, e.format);
    bytes = size(e.size);
  } else if (e.entry === 'left_out') {
    title = e.written;
    sub = `left out: ${esc(LEFT_OUT_WHY[e.kind] || e.kind)}`;
  } else {
    title = e.written;
    sub = 'not found';
  }
  return `<div class="row child" role="listitem"><span class="nopick"><span class="t">${esc(title)}</span><span class="sub">${sub}</span></span>
    <span class="meta">${bytes}</span><span></span>${where(placed)}</div>`;
}

/** `21 tracks · 18 on the watch · 3 not found · 1 left out`: the parts
 * that are zero are left out. */
function playlistCounts(u) {
  const parts = [plural(u.tracks, 'track', 'tracks')];
  if (u.tracks_on_watch) parts.push(`${u.tracks_on_watch} on the watch`);
  if (u.not_found) parts.push(`${u.not_found} not found`);
  if (u.left_out) parts.push(`${u.left_out} left out`);
  return parts.join(' · ');
}

const filtering = () => S.filters.q.trim() || S.filters.kind !== 'all' || S.filters.place !== 'everything' || S.filters.listening !== 'any';
const unitCount = () => S.units.reduce((n, u) => n + (u.unit === 'show' ? u.episodes.length : 1), 0) + S.notInLibrary.length;

let listDrawn = ''; // the HTML of the rows drawn so far

function drawMore(n) {
  const list = $('list');
  const next = rows.slice(drawn, drawn + n);
  if (!next.length) return;
  const html = next.map(rowHtml).join('');
  list.insertAdjacentHTML('beforeend', html);
  listDrawn += html;
  drawn += next.length;
}

/**
 * Draws the list again from the rows; keeps at least as many rows drawn as
 * before. When the rows drawn would come out the same, they are left as
 * they are: a listing again after a status change replaces no row.
 */
function renderList() {
  const keep = Math.max(CHUNK, drawn);
  const next = buildRows();
  draw($('shown'), `Library <span>· ${unitCount()} shown</span>`);
  if (next.length && drawn && next.slice(0, drawn).map(rowHtml).join('') === listDrawn) {
    rows = next;
    fillViewport();
    return;
  }
  rows = next;
  drawn = 0;
  listDrawn = '';
  const list = $('list');
  list.innerHTML = '';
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
    const lists = body.units.filter(u => u.unit === 'playlist' && S.expanded.has(u.id));
    const entries = await Promise.all(lists.map(u => api.playlist(u.id).then(p => p.entries, () => null)));
    S.albums.clear();
    open.forEach((u, i) => tracks[i] && S.albums.set(u.id, tracks[i]));
    S.playlists.clear();
    lists.forEach((u, i) => entries[i] && S.playlists.set(u.id, entries[i]));
  }
  if (mine !== listing) return; // a newer listing is on its way
  S.units = body.units;
  S.notInLibrary = body.not_in_library;
  S.loaded = true;
  renderList();
}

// ---------- the copy tray ----------
// Sticky at the foot of the library. Before a copy it shows what is picked
// and the plan for it (size, free space after, what is skipped), with Copy.
// The tray has four regions, each drawn only when what it shows changed:
// the copy (progress or result), notes, the main line with its buttons,
// and the listening marks.

/** The picks as a key: a plan answers for exactly these picks. */
const picksKey = () => JSON.stringify([...S.picks]);
/** The plan for the picks as they are now, or null while it is asked for. */
const currentPlan = () => (S.plan && S.planFor === picksKey() ? S.plan : null);
/** What a removal takes: the library ticks, the watch-pane ticks and the
 * tick of "The watch holds the only copy". */
const removalPicks = () => ({ids: [...S.picks], watch_paths: [...S.watchPicks], only_copies: S.onlyCopies});
const removalKey = () => JSON.stringify(removalPicks());
/** The removal plan for the ticks as they are now, or null while it is asked for. */
const currentRemovalPlan = () => (S.removalPlan && S.removalPlanFor === removalKey() ? S.removalPlan : null);

const PLAN_DEBOUNCE_MS = 120;
let planTimer = 0, planAsked = 0;
/**
 * Asks for both plans of the ticks, lightly debounced: a quick run of
 * clicks sends one of each. The copy's plan for the library ticks, the
 * removal's for those and the watch-pane ticks (spec RV1).
 */
function askPlan() {
  clearTimeout(planTimer);
  S.planError = '';
  S.removalPlanError = '';
  if (ticked() && plugged()) {
    planTimer = setTimeout(() => {
      const key = picksKey(), rkey = removalKey(), mine = ++planAsked;
      if (S.picks.size) {
        api.plan(JSON.parse(key)).then(plan => {
          if (mine === planAsked) { S.plan = plan; S.planFor = key; }
        }, e => {
          if (mine === planAsked) S.planError = e.message;
        }).then(renderTray);
      }
      api.removalPlan(JSON.parse(rkey)).then(plan => {
        if (mine === planAsked) { S.removalPlan = plan; S.removalPlanFor = rkey; }
      }, e => {
        if (mine === planAsked) S.removalPlanError = e.message;
      }).then(renderTray);
    }, PLAN_DEBOUNCE_MS);
  }
  renderTray();
}

const s = (n, one, many) => (n === 1 ? one : many);

/** The notes under the plan: skipped files, files left out, the file-count warning. */
function planNotes(plan) {
  if (!plan) return '';
  let html = '';
  if (plan.needs_converting) {
    const n = plan.needs_converting;
    html += `<p class="msg warn"><strong>${n} ${s(n, 'file needs', 'files need')} converting and will not be copied.</strong> ${esc(plan.convert_note || '')}</p>`;
  }
  if (plan.already_on_watch) {
    const n = plan.already_on_watch;
    html += `<p class="note">${n} ${s(n, 'file is', 'files are')} already on the watch and will be skipped.</p>`;
  }
  if (plan.warning) html += `<p class="msg warn"><strong>${esc(plan.warning)}</strong></p>`;
  return html + playlistLines(plan.playlists, p => p.list === 'left_out');
}

/** One line per picked playlist, as the plan or the copy gives it (the
 * wording is the app's), and its warning. `off(p)` marks a playlist that
 * is left out, whose line says why. */
function playlistLines(lists, off = () => false) {
  return (lists || []).map(p =>
    (off(p) ? `<p class="msg warn"><strong>${esc(p.name)}:</strong> ${esc(p.line)}</p>`
      : `<p class="note playlist"><span class="name">${esc(p.name)}:</span> ${esc(p.line)}</p>`)
    + (p.warning ? `<p class="msg warn"><strong>${esc(p.warning)}</strong></p>` : '')).join('');
}

/** The main line before a copy: what is picked, and what Copy would do or why it is off. */
function planLine() {
  const n = S.picks.size, plan = currentPlan();
  let head = `${n} picked`, line, off = true;
  if (!plugged()) line = 'Plug in the watch to copy.';
  else if (!n) line = 'Nothing picked yet.';
  else if (S.status && S.status.removing) line = esc(REMOVAL_RUNS);
  else if (S.planError) line = `<span class="bad">${esc(S.planError)}</span>`;
  else if (!plan) line = 'Working out the size\u2026';
  else {
    if (plan.bytes) head += ` · ${plan.estimated ? 'about ' : ''}${size(plan.bytes)}`;
    if (plan.fits) line = esc(plan.message);
    else {
      // "Does not fit: 1.2 kB too much." in red, then the sizes.
      const [first, ...rest] = plan.message.split('. ');
      line = `<span class="bad">${esc(first)}.</span> ${esc(rest.join('. '))}`;
    }
    off = !plan.fits || !plan.files;
  }
  return {html: `<p class="msg"><strong>${head}</strong><br>${line}</p>`, off};
}

// ---------- the removal part of the tray ----------
// For the ticks that are on the watch: what goes by name, the numbers, what
// only the watch holds, the playlists touched, then Remove, which takes two
// presses (spec RP1 to RP4).
const NO_WATCH_TO_REMOVE = 'Plug in the watch to remove.';
const NOT_OFFERING_TO_REMOVE = 'The watch does not offer its music storage yet, so nothing can be removed.';
const COPY_RUNS = 'A copy is running. Remove is off until it ends.';
const REMOVAL_RUNS = 'A removal is running. Copy is off until it ends.';
const WATCH_CHANGED = 'The watch changed. Look again.';

/** Whether the removal part shows: the plan has something on the watch,
 * or something only the watch holds that its tick may add. */
const removalShown = plan => !!(plan && (plan.files || plan.only_copies.items.length));

/** Why Remove is off, or '' when it is not. */
function removalOff() {
  const w = S.status && S.status.watch;
  if (w && w.state === 'not_offering') return NOT_OFFERING_TO_REMOVE;
  if (!plugged()) return NO_WATCH_TO_REMOVE;
  if (copying() || (S.status && S.status.copying)) return COPY_RUNS;
  return '';
}

/** One line per item that goes: its name and how many files. */
const goingItems = items => `<div class="steps going">${items.map(i => `<div class="step"><span class="name">${esc(i.name)}</span>
  <span class="s">${plural(i.files.length, 'file', 'files')}</span></div>`).join('')}</div>`;

function removalPart(plan, clear) {
  const files = plan.files;
  let html = '<p class="label">Remove from the watch</p>';
  html += files
    ? `<p class="msg"><strong>${esc(plan.message)}</strong><br>${size(plan.free_after)} free after the removal.</p>`
    : '<p class="msg"><strong>Nothing to remove yet.</strong> What is ticked is held only by the watch: tick it below to remove it.</p>';
  if (plan.items.length) html += goingItems(plan.items);
  const only = plan.only_copies.items;
  if (only.length) {
    // What exists only on the watch is pointed out before it goes (spec RP2).
    // Off at first: without it, these stay and the rest still goes.
    html += `<div class="only"><p class="msg warn"><strong>The watch holds the only copy</strong></p>${goingItems(only)}
      <button class="opt tick" data-act="only-copies" aria-pressed="${S.onlyCopies}"><span class="box"></span>Remove these too: there is no copy in the library</button></div>`;
  }
  // The playlists on the watch that name a file about to go, as the plan words it (spec RP3).
  html += (plan.lists || []).map(l => `<p class="note playlist"><span class="name">${esc(l.name)}:</span> ${esc(l.line)}</p>`).join('');
  // The plan cannot list them: they are known only once the files are gone.
  if (files) html += '<p class="note">Folders left empty are removed too.</p>';
  const off = removalOff();
  let line = '', acts;
  if (!off && files && confirming(plan)) {
    // The second press, in place of the first (spec RP4).
    line = `<p class="msg"><strong>Remove ${plural(files, 'file', 'files')} from the watch?</strong> This cannot be undone on the watch.</p>`;
    acts = `<button class="btn plain" data-act="remove-back">Back</button>
      <button class="btn" data-act="remove-yes">Yes, remove ${plural(files, 'file', 'files')}</button>`;
  } else {
    if (off) line = `<p class="msg">${esc(off)}</p>`;
    else if (S.removalNote) line = `<p class="msg warn"><strong>${esc(S.removalNote)}</strong></p>`;
    acts = `${clear}<button class="btn" data-act="remove"${off || !files ? ' disabled' : ''}>Remove from the watch</button>`;
  }
  html += `<div class="trayline"><div class="rline">${line}</div><div class="acts">${acts}</div></div>`;
  return html;
}

/** Whether the second press is offered for `plan`: only for the plan and
 * the ticks it was offered for; any change goes back to the first press. */
const confirmKey = plan => `${plan.key} ${removalKey()}`;
const confirming = plan => S.confirming === confirmKey(plan);

// A removal shows in the tray from its start until Close: each item with
// its step, the total as a level bar, the playlists touched, then the result.
const REMOVAL_LABEL = {running: 'Removing', done: 'Removal finished', cancelled: 'Removal cancelled', stopped: 'Removal stopped', refused: 'Removal did not start'};
const REMOVAL_STEP = {waiting: 'waiting', removed: 'removed', already_gone: 'already gone', refused: 'refused', left: 'left on the watch'};
const REMOVAL_TONE = {removed: 'done', already_gone: 'done', refused: 'failed'};

function removalView(r) {
  const t = r.totals;
  const share = t.bytes ? t.bytes_done / t.bytes : t.files ? t.removed / t.files : 0;
  // A reason names the step already ("the watch refused: ..."): it stands alone.
  const stepText = x => (x.step === 'refused' && x.why ? esc(x.why) : esc(REMOVAL_STEP[x.step] || x.step) + (x.why ? `: ${esc(x.why)}` : ''));
  const steps = r.items.map(i => `<div class="step"><span class="name">${esc(i.name)}</span>
    <span class="s ${REMOVAL_TONE[i.step] || ''}">${stepText(i)}</span></div>`
    // A file the watch refused, by name, under an item of several files.
    + (i.files.length > 1 ? i.files.filter(f => f.step === 'refused').map(f => `<div class="step file"><span class="name">${esc(fileName(f.watch_path))}</span>
    <span class="s failed">${stepText(f)}</span></div>`).join('') : '')).join('');
  const lists = (r.lists || []).map(l => (l.step === 'not_written'
    ? `<p class="msg warn"><strong>${esc(l.name)}:</strong> ${esc(l.line)}</p>`
    : `<p class="note playlist"><span class="name">${esc(l.name)}:</span> ${esc(l.line)}</p>`)).join('');
  return `<p class="label">${REMOVAL_LABEL[r.state] || 'Removal'} <span>${t.removed} of ${t.files}</span></p>
    <div class="bar" role="progressbar" aria-label="Removed" aria-valuemin="0" aria-valuemax="${t.files}" aria-valuenow="${t.removed}"><i class="add" style="width:${(100 * share).toFixed(1)}%"></i></div>
    <div class="steps">${steps}</div>${lists}`;
}

/** The result line of a removal that is over: the app's words. */
function removalLine(r) {
  const folders = r.folders && r.folders.length
    ? ` <span class="note">${r.folders.length === 1 ? '1 folder' : `${r.folders.length} folders`} left empty removed too.</span>` : '';
  switch (r.state) {
    case 'running': return '';
    case 'stopped': return `<p class="msg bad"><strong>${esc(r.line)}</strong> What is left stays ticked.</p>`;
    case 'refused': return `<p class="msg bad"><strong>The removal did not start.</strong> ${esc(r.line)}</p>`;
    case 'cancelled': return `<p class="msg"><strong>${esc(r.line)}</strong> What was removed stays removed; what is left stays ticked.${folders}</p>`;
    default: return `<p class="msg"><strong>${esc(r.line)}</strong>${folders}</p>`;
  }
}

function removalActs(r) {
  if (r.state === 'running') {
    return S.stopping
      ? '<button class="btn plain" data-act="cancel-removal" disabled>Stopping after this file\u2026</button>'
      : '<button class="btn plain" data-act="cancel-removal">Cancel after this file</button>';
  }
  return '<span></span><button class="btn plain" data-act="close-removal">Close</button>';
}

// A copy shows in the tray from its start until Close: each picked item
// with its step, the total as a level bar, then the result.
const copying = () => !!(S.copy && S.copy.state === 'running');
/** Whether a removal this page follows runs. */
const removing = () => !!(S.removal && S.removal.state === 'running');
/** While a copy or a removal runs, ticking is off. */
const busy = () => copying() || removing();
const STEP_WORDS = {
  waiting: 'waiting', converting: 'converting', copying: 'copying', checking: 'checking', done: 'done',
  failed: 'failed', not_copied: 'not copied', already_on_watch: 'already on the watch', needs_converting: 'needs converting',
};
const STEP_TONE = {converting: 'live', copying: 'live', checking: 'live', done: 'done', failed: 'failed', needs_converting: 'failed'};
/** The steps of a playlist's list after which the playlist is on the watch. */
const LIST_DONE = new Set(['written', 'not_checked', 'already_on_watch']);
const COPY_LABEL = {running: 'Copying', done: 'Copy finished', cancelled: 'Copy cancelled', stopped: 'Copy stopped', refused: 'Copy did not start'};

function copyView(c) {
  const t = c.totals;
  const share = t.bytes ? t.bytes_done / t.bytes : c.of ? c.copied / c.of : 0;
  const stepText = i => {
    const word = STEP_WORDS[i.step] || i.step;
    // A reason that starts with the step says it whole.
    if (!i.why) return esc(word);
    return i.why.startsWith(word) ? esc(i.why) : `${esc(word)}: ${esc(i.why)}`;
  };
  const steps = c.items.map(i => `<div class="step"><span class="name">${esc(i.name)}</span>
    <span class="s ${STEP_TONE[i.step] || ''}">${stepText(i)}</span></div>`).join('');
  return `<p class="label">${COPY_LABEL[c.state] || 'Copy'} <span>${c.copied} of ${c.of}</span></p>
    <div class="bar" role="progressbar" aria-label="Copied" aria-valuemin="0" aria-valuemax="${c.of}" aria-valuenow="${c.copied}"><i class="add" style="width:${(100 * share).toFixed(1)}%"></i></div>
    <div class="steps">${steps}</div>${playlistLines(c.playlists, p => p.list === 'left_out' || p.list === 'not_written')}`;
}

/** The result line of a copy that is over. */
function copyLine(c) {
  const unplug = c.unplug ? ` ${esc(c.unplug)}` : '';
  switch (c.state) {
    // Waiting for the watch after the connection broke: the copy goes on
    // by itself once it is back.
    case 'running': return c.waiting_for_watch ? `<p class="msg warn">${esc(c.line)}</p>` : '';
    // No unplug hint here: Retry comes first, and the hint follows the copy
    // that finishes.
    case 'stopped': return `<p class="msg bad"><strong>${esc(c.line)}</strong> ${esc(c.reason || '')}</p>`;
    case 'cancelled': return `<p class="msg"><strong>${esc(c.line)}</strong> Cancelled: what was copied stays on the watch, the rest was not copied.${unplug}</p>`;
    case 'refused': return `<p class="msg bad"><strong>The copy did not start.</strong> ${esc(c.reason || c.line)}</p>`;
    default: return `<p class="msg"><strong>${esc(c.line)}</strong>${unplug}</p>`;
  }
}

function copyActs(c) {
  if (c.state === 'running') {
    return S.cancelling
      ? '<button class="btn plain" data-act="cancel" disabled>Stopping after this file\u2026</button>'
      : '<button class="btn plain" data-act="cancel">Cancel after this file</button>';
  }
  const failed = c.items.filter(i => i.step === 'failed').length;
  const retry = failed ? `<button class="btn" data-act="retry-copy"${plugged() ? '' : ' disabled'}>Retry ${failed} failed</button>` : '';
  return `<span>${retry}</span><button class="btn plain" data-act="close-copy">Close</button>`;
}

// The list always keeps room for about four rows: the tray takes what is
// left of the window below the list's top (with the page at its top) and
// scrolls inside itself beyond that, never less than room for its head and
// its buttons.
const LIST_ROOM_ROWS = 4;
const TRAY_MIN_PX = 150;

function fitTray() {
  const list = $('list');
  const top = list.getBoundingClientRect().top + scrollY;
  const row = list.querySelector('.row');
  const rowHeight = row ? row.getBoundingClientRect().height + 1 : 54;
  const max = Math.max(TRAY_MIN_PX, Math.floor(innerHeight - top - LIST_ROOM_ROWS * rowHeight));
  const value = `${max}px`;
  if ($('tray').style.maxHeight !== value) $('tray').style.maxHeight = value;
}

function renderTray() {
  fitTray();
  // While a copy or a removal shows, its buttons stay in view at the foot.
  $('tray').classList.toggle('job', !!(S.removal || S.copy));
  const r = S.removal;
  if (r) {
    $('tray').classList.toggle('over', r.state !== 'running');
    draw($('tray-copy'), removalView(r));
    draw($('tray-notes'), removalLine(r));
    draw($('tray-line'), '');
    draw($('tray-acts'), removalActs(r));
    draw($('tray-remove'), '');
    draw($('tray-marks'), '');
    return;
  }
  const c = S.copy;
  if (c) {
    // The result above its buttons: Retry on the left, Close on the right.
    $('tray').classList.toggle('over', c.state !== 'running');
    draw($('tray-copy'), copyView(c));
    const failed = c.items.some(i => i.step === 'failed');
    draw($('tray-notes'), copyLine(c) + (failed && !plugged() ? '<p class="note">Plug in the watch, then retry.</p>' : ''));
    draw($('tray-line'), '');
    draw($('tray-acts'), copyActs(c));
    draw($('tray-remove'), '');
    draw($('tray-marks'), '');
    return;
  }
  $('tray').classList.remove('over');
  const {html, off} = planLine();
  const removal = currentRemovalPlan();
  const plan = currentPlan();
  // With something to remove, the copy part shows only when the copy has
  // something to do (spec RV1); Clear then goes with Remove.
  const copyShown = !ticked() || !removalShown(removal) && S.picks.size > 0 || (S.picks.size > 0 && (S.planError
    ? true : !!plan && !!(plan.files || plan.lists || plan.needs_converting || !plan.fits)));
  const clear = ticked() ? '<button class="btn plain" data-act="clear">Clear</button>' : '';
  draw($('tray-copy'), '');
  draw($('tray-notes'), copyShown && plan ? planNotes(plan) : '');
  draw($('tray-line'), copyShown ? html : '');
  draw($('tray-acts'), copyShown ? `${clear}
    <button class="btn" data-act="copy"${off ? ' disabled' : ''}>Copy to the watch</button>` : '');
  // A line between the parts only when both show.
  $('tray-remove').classList.toggle('apart', copyShown);
  draw($('tray-remove'), removalShown(removal) ? removalPart(removal, copyShown ? '' : clear)
    : S.removalNote ? `<p class="msg">${esc(S.removalNote)}</p>` : '');
  draw($('tray-marks'), listenedPicks().length
    ? `<span class="label">Mark picked</span>${['new', 'started', 'finished'].map(state =>
      `<button class="chip ${state}" data-act="mark" data-value="${state}">${state}</button>`).join('')}`
    : '');
}

// ---------- following a copy ----------
// While a copy runs the page asks for it every 250 ms, and stops asking
// when it is over. Then the watch's files and the list are read again, so
// what was copied shows as on the watch, and the picks that were copied
// are let go. The status poll goes on every second throughout.
const COPY_POLL_MS = 250;
let followingCopy = false;
const sleep = ms => new Promise(r => setTimeout(r, ms));

/** Shows `report` in the tray; picking is off while a copy runs. */
function showCopy(report) {
  const wasRunning = copying();
  S.copy = report;
  if (!copying()) S.cancelling = false;
  if (wasRunning !== copying()) { renderList(); renderWatch(); renderFilters(); }
  renderTray();
}

async function followCopy(report) {
  showCopy(report);
  if (followingCopy) return;
  followingCopy = true;
  try {
    while (copying()) {
      await sleep(COPY_POLL_MS);
      try {
        showCopy(await api.copyNow());
        clearProblem('copy');
      } catch (e) {
        showProblem(e, 'copy');
        await sleep(POLL_MS);
      }
    }
  } finally {
    followingCopy = false;
  }
  await copyOver();
}

async function copyOver() {
  for (const item of S.copy.items) {
    if (item.step === 'done' || item.step === 'already_on_watch') S.picks.delete(item.id);
  }
  // A playlist whose tracks all came with another has no item of its own:
  // its list says whether it is on the watch now.
  for (const p of S.copy.playlists || []) {
    if (LIST_DONE.has(p.list)) S.picks.delete(p.id);
  }
  // The watch as it is now (it may have been unplugged): with the key
  // forgotten, the status reads its files again, lists the library again
  // and asks for the plan of what is still picked.
  watchKey = '';
  await onStatus(await api.status());
}

/** Any change of the ticks goes back to the first press of Remove, and
 * the line of the last refusal goes. */
function ticksChanged() {
  S.confirming = '';
  S.removalNote = '';
}

/** Ticks or unticks a file or list in the watch pane by its watch path
 * (spec RV4). */
function toggleWatchPick(path) {
  setWatchPicks([path], !S.watchPicks.has(path));
}

/** The tick of a group in the watch pane: ticks all its files unless all
 * are ticked, then unticks them all. */
function toggleWatchGroup(kind, folder) {
  const paths = S.watchFiles[kind].map(f => f.path).filter(p => folderOf(p) === folder);
  setWatchPicks(paths, !paths.every(p => S.watchPicks.has(p)));
}

/** Ticks (`on`) or unticks the watch paths `paths`, then asks for the plan
 * once. The tick of "The watch holds the only copy" goes back to off. */
function setWatchPicks(paths, on) {
  if (busy()) return;
  if (S.copy) S.copy = null;
  if (S.removal) S.removal = null;
  for (const p of paths) on ? S.watchPicks.add(p) : S.watchPicks.delete(p);
  S.onlyCopies = false;
  ticksChanged();
  renderWatch();
  renderList();
  askPlan();
}

// ---------- following a removal ----------
// As a copy: asked for every 250 ms while it runs. Once over, the ticks of
// what is gone are let go, what is left stays ticked, and the watch and the
// list are read again, so the rows show what is on the watch now (spec RR3).
let followingRemoval = false;

/** Shows `report` in the tray; ticking is off while a removal runs. */
function showRemoval(report) {
  const wasRunning = removing();
  S.removal = report;
  if (!removing()) S.stopping = false;
  if (wasRunning !== removing()) { renderList(); renderWatch(); renderFilters(); }
  renderTray();
}

async function followRemoval(report) {
  showRemoval(report);
  if (followingRemoval) return;
  followingRemoval = true;
  try {
    while (removing()) {
      await sleep(COPY_POLL_MS);
      try {
        showRemoval(await api.removalNow());
        clearProblem('removal');
      } catch (e) {
        showProblem(e, 'removal');
        await sleep(POLL_MS);
      }
    }
  } finally {
    followingRemoval = false;
  }
  await removalOver();
}

async function removalOver() {
  const r = S.removal;
  S.confirming = '';
  if (r.state === 'refused' && r.line === WATCH_CHANGED) {
    // The watch is not what the owner confirmed: back to the plan, looked
    // at again, and the first press (spec RP4).
    S.removal = null;
    S.removalNote = WATCH_CHANGED;
  } else {
    for (const item of r.items) {
      if (item.step === 'removed' || item.step === 'already_gone') {
        S.picks.delete(item.id);
        S.watchPicks.delete(item.id);
      }
      // A file ticked in the watch pane that went with a library tick.
      for (const f of item.files) if (f.step === 'removed' || f.step === 'already_gone') S.watchPicks.delete(f.watch_path);
    }
    S.onlyCopies = false;
  }
  // The watch as it is now: with the key forgotten, the status reads its
  // files again, lists the library again and asks for both plans.
  watchKey = '';
  await onStatus(await api.status());
  renderTray();
}

/** Picks or unpicks one unit, and shows it on its row and in the tray. */
function togglePick(id) {
  if (busy()) return;
  if (S.copy) S.copy = null; // a new pick closes the result of the last copy
  if (S.removal) S.removal = null; // and of the last removal
  ticksChanged();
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
  askPlan();
}

// ---------- the listening state ----------
// Episodes and books are new, started or finished. A click on the state
// steps it; the marks in the tray set one state for everything picked.

/** The picks that have a listening state: episodes and books. An id
 * starts with its kind; shows and the files of a book cannot be picked. */
const listenedPicks = () => [...S.picks].filter(id => id.startsWith('podcast:') || id.startsWith('audiobook:'));

/** Shows new listening states (id -> state) without listing again, unless
 * a listening filter is on: then an item may have to leave the list. */
function showListening(states) {
  for (const u of S.units) {
    if (u.unit === 'book' && states[u.id]) u.listening = states[u.id];
    if (u.unit === 'show') for (const e of u.episodes) if (states[e.id]) e.listening = states[e.id];
  }
  if (S.filters.listening !== 'any') return loadLibrary();
  for (const [id, state] of Object.entries(states)) {
    // The button stays the same element, so it keeps the focus.
    for (const b of $('list').querySelectorAll(`[data-act="step"][data-id="${CSS.escape(id)}"]`)) {
      b.className = `chip ${state}`;
      b.textContent = state;
    }
  }
}

// ---------- the lines above the library ----------
// The dotfile missing, a folder not reachable, a scan under way, the state
// kept outside the library: each is one plain line.
const allFolders = st => ['music', 'podcasts', 'audiobooks', 'playlists'].flatMap(k => (st.library[k] || []).map(f => ({...f, kind: k})));

function renderLibNotes() {
  const st = S.status;
  let html = '';
  if (S.newBuild) {
    html += `<div class="problem"><p class="msg warn"><strong>The app was updated.</strong> This page is still the old one. Reloading clears what is ticked.</p>
      <button class="btn" data-act="reload">Reload</button></div>`;
  }
  if (!st.config.found && st.config.note) {
    const [first, ...rest] = st.config.note.split('. ');
    html += `<div class="problem"><p class="msg"><strong>${esc(first)}.</strong> ${esc(rest.join('. '))}</p></div>`;
  }
  const lost = allFolders(st).filter(f => f.reachable === false);
  if (lost.length) {
    html += `<div class="problem">${lost.map(f =>
      `<p class="msg bad"><strong>${f.kind === 'playlists' ? 'Playlist' : 'Library'} folder not found</strong> at ${esc(f.path)}. Is the share mounted?</p>`).join('')}
      <button class="btn" data-act="rescan">Retry</button></div>`;
  }
  const scan = st.scan;
  if (scan.running) {
    const pct = scan.files_found ? Math.min(100, 100 * scan.files_read / scan.files_found) : 0;
    html += `<div class="scanning"><p class="note">Reading the library: ${scan.files_read.toLocaleString('en')} of ${scan.files_found.toLocaleString('en')} files</p>
      <div class="bar"><i class="add" style="width:${pct.toFixed(1)}%"></i></div></div>`;
  }
  // The state kept on this computer only: a quiet line.
  if (st.state_file && st.state_file.note) html += `<p class="note kept">${esc(st.state_file.note)}</p>`;
  draw($('libnotes'), html);
  fitTray(); // a line above the library moves the list down
}

// ---------- the folders screen ----------
// Only the desktop app lets the page choose the library folders (spec WS1
// to WS8). On a first start the screen shows instead of the two panes;
// later "Folders" in the library pane opens it with the folders in use.
const FOLDER_KINDS = [['music', 'Music'], ['podcasts', 'Podcasts'], ['audiobooks', 'Audiobooks'], ['playlists', 'Playlists']];

/** Takes in what the app says about the folders. */
function applyFolders(f) {
  S.folders = f;
  if (!f.offered) return;
  document.title = 'Wristband';
  $('folders-open').hidden = false;
  if (f.needs_setup) openScreen('first', f);
}

/** Shows the screen instead of the panes, filled from `f` (an answer of
 * /api/folders). `mode` is 'first' (Start) or 'change' (Save, Cancel). */
function openScreen(mode, f) {
  const lists = {};
  for (const [kind] of FOLDER_KINDS) lists[kind] = f[kind] && f[kind].length ? [...f[kind]] : [''];
  if (mode === 'first' && f.suggested_music && !f.music.length) lists.music = [f.suggested_music];
  S.screen = {mode, lists, error: '', refused: [], saving: false, notNow: f.not_now || '', busy: !!f.not_now, asked: 0};
  $('app').hidden = true;
  $('setup').hidden = false;
  renderScreen();
  const first = $('setup').querySelector('input');
  if (first) atEnd(first);
}

function renderScreen() {
  const sc = S.screen;
  $('setup-head').innerHTML = `${WATCH_SVG}<div><h1 id="setup-name">Wristband</h1><p>${sc.mode === 'first' ? 'First start' : 'Folders'}</p></div>`;
  $('setup-line').innerHTML = sc.mode === 'first'
    ? `<strong>Which folders hold your audio?</strong> ${S.folders.can_choose ? 'Choose a folder, or type its full path, such as ~/Music.' : 'Type a full path, such as ~/Music.'}`
    : '<strong>The folders the library is read from.</strong> Saving reads the library again.';
  $('setup-kinds').innerHTML = FOLDER_KINDS.map(([kind, name]) => `<fieldset class="kind" data-kind="${kind}">
    <legend class="label">${name}${kind === 'music' ? '' : ' <span>· optional</span>'}</legend>
    ${sc.lists[kind].map((path, i) => { const no = refusalOf(kind, path); return `<div class="frow"><input type="text" data-kind="${kind}" data-i="${i}" value="${esc(path)}"
      aria-label="${name} folder"${no ? ` aria-invalid="true" aria-describedby="why-${kind}-${i}"` : ''} placeholder="~/folder or /full/path" spellcheck="false" autocomplete="off">${S.folders.can_choose
      ? `<button type="button" class="btn plain" data-act="choose-folder" data-kind="${kind}" data-i="${i}">Choose</button>` : ''}<button type="button"
      class="drop" data-act="drop-folder" data-kind="${kind}" data-i="${i}" aria-label="Remove this ${name.toLowerCase()} folder" title="Remove this folder">\u00d7</button></div>${no
      ? `<p class="msg bad why" id="why-${kind}-${i}" data-i="${i}" role="alert">${esc(no.path)} ${esc(no.reason)}.</p>` : ''}`; }).join('')}
    <button type="button" class="more" data-act="add-folder" data-kind="${kind}">+ add a folder</button>
    </fieldset>`).join('');
  draw($('setup-error'), sc.error ? `<p class="msg bad"><strong>${esc(sc.error)}</strong></p>` : '');
  $('setup-acts').innerHTML = `${sc.mode === 'change' ? '<button type="button" class="btn plain" data-act="cancel-folders">Cancel</button>' : ''}<button type="submit" class="btn" id="setup-go">${sc.mode === 'first' ? 'Start' : 'Save'}</button>`;
  screenButtons();
}

/** Puts the focus in `field`, after what it holds. */
function atEnd(field) {
  field.focus();
  field.setSelectionRange(field.value.length, field.value.length);
}

/** The refusal of the folder `path` of `kind` in the last answer, if any. */
const refusalOf = (kind, path) => S.screen.refused.find(r => r.kind === kind && r.path === path.trim());

/** Draws the screen again and puts the focus in field `i` of `kind`. */
function renderScreenAt(kind, i) {
  renderScreen();
  const fields = $('setup').querySelectorAll(`input[data-kind="${kind}"]`);
  const field = fields[Math.min(i, fields.length - 1)];
  if (field) atEnd(field);
}

/** Puts what is typed into the screen's lists. */
function readFields() {
  for (const [kind] of FOLDER_KINDS) {
    S.screen.lists[kind] = [...$('setup').querySelectorAll(`input[data-kind="${kind}"]`)].map(i => i.value);
  }
}

/** The folders to send: blank fields are dropped. */
function wantedFolders() {
  const wanted = {};
  for (const [kind] of FOLDER_KINDS) wanted[kind] = S.screen.lists[kind].map(p => p.trim()).filter(Boolean);
  return wanted;
}

/** Start or Save is off while no field holds a path, while saving, and
 * while a copy or a removal runs (the line says so). */
function screenButtons() {
  readFields();
  const none = Object.values(wantedFolders()).every(list => !list.length);
  $('setup-go').disabled = none || S.screen.saving || !!S.screen.notNow;
  draw($('setup-note'), S.screen.notNow ? `<span class="warn">${esc(S.screen.notNow)}</span>` : '');
}

/** Whether a copy or a removal runs, as the last status says. */
const jobRuns = () => !!(S.status && (S.status.copying || S.status.removing));

/** While the screen shows, a copy or a removal that starts or ends is
 * asked about again: whether the folders can be changed now. */
async function screenFollows() {
  const sc = S.screen;
  if (!sc || sc.busy === jobRuns()) return;
  sc.busy = jobRuns();
  const mine = ++sc.asked;
  const f = await api.folders();
  // The newest answer wins: an older one may say a job still runs.
  if (S.screen !== sc || mine !== sc.asked) return;
  sc.notNow = f.not_now || '';
  screenButtons();
}

async function saveFolders() {
  const sc = S.screen;
  readFields();
  sc.saving = true;
  sc.error = '';
  sc.refused = [];
  screenButtons();
  const answer = await api.saveFolders(wantedFolders());
  sc.saving = false;
  if (answer.ok) return foldersSaved(answer.json);
  // A folder refused shows at its field, with the path and the reason as
  // the app words them; any other refusal under the fields.
  sc.refused = (answer.json && answer.json.refused) || [];
  const atFields = sc.refused.length && sc.refused.every(r => (sc.lists[r.kind] || []).some(p => p.trim() === r.path));
  sc.error = atFields ? '' : answer.error;
  renderScreen();
  const first = $('setup').querySelector('input[aria-invalid="true"]');
  if (first) atEnd(first);
}

/** Back to the panes, with the focus on "Folders". */
function closeScreen() {
  S.screen = null;
  $('setup').hidden = true;
  $('app').hidden = false;
  $('folders-open').focus({preventScroll: true});
}

/** The folders are in place: back to the panes, which follow the new scan. */
async function foldersSaved(f) {
  S.folders = f;
  closeScreen();
  // The ticks, the opened rows and the plans belong to the old library.
  S.picks.clear();
  S.watchPicks.clear();
  S.onlyCopies = false;
  ticksChanged();
  S.expanded.clear();
  S.albums.clear();
  S.playlists.clear();
  S.plan = null;
  S.planFor = '';
  S.removalPlan = null;
  S.removalPlanFor = '';
  if (S.copy && S.copy.state !== 'running') S.copy = null;
  if (S.removal && S.removal.state !== 'running') S.removal = null;
  renderWatch();
  askPlan();
  libraryKey = '';
  await onStatus(await api.status());
}

$('setup').addEventListener('input', () => { if (S.screen) screenButtons(); });
// Escape cancels a change of folders; a first start has nothing to go back to.
$('setup').addEventListener('keydown', e => {
  if (e.key !== 'Escape' || !S.screen || S.screen.mode !== 'change') return;
  e.preventDefault();
  closeScreen();
});
// Enter in a field does what Start (or Save) does, unless it is off.
$('setup').addEventListener('submit', e => {
  e.preventDefault();
  if (!S.screen || $('setup-go').disabled) return;
  saveFolders().catch(err => { S.screen.saving = false; S.screen.error = String(err.message || err); renderScreen(); });
});

// ---------- following the app ----------
// The page asks for the status every second. The watch pane and the list
// are drawn again only when what they show has changed. While a scan runs
// the list is listed again at most every 3 s, so it grows as the scan
// publishes.
const POLL_MS = 1000;
const SCAN_RELIST_MS = 3000;
let watchKey = '', libraryKey = '', lastScanRelist = 0;

let watchAsked = 0;
/**
 * Reads the watch's files again and draws the pane. The newest read wins:
 * gives false when a newer one overtook it, or when the watch was not
 * there by the time the files were read.
 */
async function refreshWatchFiles() {
  const mine = ++watchAsked;
  const files = plugged() ? await api.watchFiles() : null;
  if (mine !== watchAsked) return false;
  S.watchFiles = files;
  renderWatch();
  return !files || files.state === 'plugged_in';
}

async function onStatus(status) {
  // A script with no build counts as older than any app that names one.
  S.newBuild = status.build && status.build !== SCRIPT_BUILD ? status.build : null;
  if (S.newBuild && reloadsByItself(S.newBuild)) {
    location.reload();
    return;
  }
  S.status = status;
  renderLibNotes();
  let relist = false;
  const wkey = JSON.stringify(status.watch);
  if (wkey !== watchKey) {
    // Only once its files are here, so a failed or overtaken fetch is tried again.
    if (await refreshWatchFiles()) watchKey = wkey;
    renderFilters();
    askPlan(); // the free space, and what is on the watch, may have changed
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
  // A copy or a removal another window started turns the other off (spec
  // RP5); a removal shows in the tray as if started here.
  if (status.removing && !removing() && !followingRemoval) {
    api.removalNow().then(r => { if (r.state === 'running' && !removing()) followRemoval(r); }, e => showProblem(e, 'removal'));
  }
  renderTray();
  if (S.screen) await screenFollows();
}

async function poll() {
  try {
    await onStatus(await api.status());
    clearProblem('status');
  } catch (e) {
    showProblem(e, 'status'); // the app may be restarting: try again
  }
  setTimeout(poll, POLL_MS);
}

// ---------- when a call fails ----------
// A call to the app that fails (the app is gone, a refusal) shows as one
// line with the error's text at the top of the tray, which is always in
// view. It goes when the same kind of call works again.
const PROBLEM_WORDS = {status: 'The app does not answer', copy: 'Cannot follow the copy', removal: 'Cannot follow the removal', action: 'That did not work'};

function showProblem(error, from) {
  const text = error instanceof TypeError ? 'the app cannot be reached' : String(error.message || error);
  S.problems.set(from, `${PROBLEM_WORDS[from]}: ${text}`);
  renderProblem();
}

function clearProblem(from) {
  if (S.problems.delete(from)) renderProblem();
}

function renderProblem() {
  const lines = [...S.problems.values()];
  draw($('problem'), lines.length ? `<p class="msg bad"><strong>${esc(lines[lines.length - 1])}</strong></p>` : '');
}

// ---------- what the user does ----------
const actions = {
  pick: b => togglePick(b.dataset.id),
  'pick-watch': b => toggleWatchPick(b.dataset.id),
  'pick-watch-group': b => toggleWatchGroup(b.closest('details').dataset.kind, b.dataset.id),
  filter(b) {
    S.filters[b.dataset.group] = b.dataset.value;
    if (!hasListening()) S.filters.listening = 'any';
    renderFilters();
    return loadLibrary();
  },
  clear() {
    S.picks.clear();
    S.watchPicks.clear();
    S.onlyCopies = false;
    ticksChanged();
    renderList();
    renderWatch();
    askPlan();
  },
  async copy() {
    followCopy(await api.startCopy([...S.picks]));
  },
  async cancel(b) {
    // Off at once; "Stopping" only once the app has taken the cancel.
    b.disabled = true;
    try {
      const report = await api.cancelCopy();
      S.cancelling = true;
      showCopy(report);
    } finally {
      b.disabled = false;
    }
  },
  async 'retry-copy'() {
    followCopy(await api.retryCopy());
  },
  'close-copy'() {
    S.copy = null;
    renderTray();
  },
  remove() {
    const plan = currentRemovalPlan();
    if (!plan) return;
    S.removalNote = '';
    S.confirming = confirmKey(plan);
    renderTray();
  },
  async 'pick-finished'() {
    if (busy()) return;
    const body = await api.finishedOnWatch();
    const ids = body.units.flatMap(u => (u.unit === 'show' ? u.episodes.map(e => e.id) : u.unit === 'book' ? [u.id] : []));
    if (S.copy) S.copy = null;
    if (S.removal) S.removal = null;
    for (const id of ids) S.picks.add(id);
    ticksChanged();
    if (!ids.length) S.removalNote = 'Nothing finished is on the watch.';
    renderList();
    askPlan();
  },
  'only-copies'() {
    S.onlyCopies = !S.onlyCopies;
    S.confirming = '';
    S.removalNote = '';
    askPlan();
  },
  'remove-back'() {
    S.confirming = '';
    renderTray();
  },
  async 'remove-yes'() {
    const plan = currentRemovalPlan();
    if (!plan || !confirming(plan)) return;
    S.confirming = '';
    let report;
    try {
      report = await api.startRemoval(removalPicks(), plan.key);
    } catch (e) {
      if (e.message !== WATCH_CHANGED) { renderTray(); throw e; }
      // The watch as last seen is not what the plan showed: look again.
      S.removalNote = WATCH_CHANGED;
      S.removalPlanFor = '';
      askPlan();
      return;
    }
    followRemoval(report);
  },
  async 'cancel-removal'(b) {
    b.disabled = true;
    try {
      const report = await api.cancelRemoval();
      S.stopping = true;
      showRemoval(report);
    } finally {
      b.disabled = false;
    }
  },
  'close-removal'() {
    S.removal = null;
    renderTray();
  },
  async step(b) {
    const {id, listening} = await api.step(b.dataset.id);
    await showListening({[id]: listening});
  },
  'open-watch-group'(b) {
    const key = groupKey(b.closest('details').dataset.kind, b.dataset.id);
    S.watchOpen.has(key) ? S.watchOpen.delete(key) : S.watchOpen.add(key);
    renderWatch();
  },
  fold(b) {
    // The click opens or folds the section after this.
    S.folds.set(b.dataset.value, !b.parentElement.open);
  },
  async mark(b) {
    const body = await api.setListening(listenedPicks(), b.dataset.value);
    await showListening(body.listening);
  },
  async 'choose-folder'(b) {
    const field = $('setup').querySelector(`input[data-kind="${b.dataset.kind}"][data-i="${b.dataset.i}"]`);
    b.disabled = true;
    try {
      const {chosen} = await api.chooseFolder(field.value.trim());
      if (chosen) field.value = chosen;
    } finally {
      b.disabled = false;
    }
    // A folder chosen counts like one typed: Start or Save follows it.
    screenButtons();
    atEnd(field);
  },
  async 'open-folders'() {
    // The folders as they are now, also when another window changed them.
    const f = await api.folders();
    S.folders = f;
    openScreen('change', f);
  },
  'cancel-folders': () => closeScreen(),
  'add-folder'(b) {
    readFields();
    const list = S.screen.lists[b.dataset.kind];
    list.push('');
    renderScreenAt(b.dataset.kind, list.length - 1);
  },
  'drop-folder'(b) {
    readFields();
    const list = S.screen.lists[b.dataset.kind], i = Number(b.dataset.i);
    // The last field of a kind stays, emptied.
    if (list.length > 1) list.splice(i, 1); else list[0] = '';
    renderScreenAt(b.dataset.kind, i);
  },
  'retry-watch': b => api.retryWatch(b.dataset.path),
  'wake-watch': b => api.wakeWatch(b.dataset.path),
  rescan: () => api.rescan(),
  reload() {
    rememberReload(S.newBuild);
    location.reload();
  },
  async expand(b) {
    const id = b.dataset.id, unit = S.units.find(u => u.id === id);
    if (!unit) return;
    if (unit.unit === 'album' && !isOpen(unit) && !S.albums.has(id)) S.albums.set(id, (await api.album(id)).tracks);
    if (unit.unit === 'playlist' && !isOpen(unit) && !S.playlists.has(id)) S.playlists.set(id, (await api.playlist(id)).entries);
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
  if (act) {
    Promise.resolve(act(b, e)).then(() => clearProblem('action'), err => showProblem(err, 'action'));
  }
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
// A copy that runs already (started before a reload, or from another
// window) shows at once.
api.copyNow().then(c => { if (c.state === 'running') followCopy(c); }, e => showProblem(e, 'copy'));
// And so does a removal.
api.removalNow().then(r => { if (r.state === 'running') followRemoval(r); }, e => showProblem(e, 'removal'));
// "/" jumps to the search from anywhere but a text field.
document.addEventListener('keydown', e => {
  if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey || S.screen) return;
  if (e.target.matches('input, textarea, select, [contenteditable]')) return;
  e.preventDefault();
  $('q').focus();
  $('q').select();
});

addEventListener('scroll', () => requestAnimationFrame(fillViewport), {passive: true});
addEventListener('resize', () => requestAnimationFrame(() => { fillViewport(); fitTray(); }));
// What the app says about the folders first: the desktop app may want them
// chosen before anything else.
// The panes stay out of sight until then, so a first start does not flash them.
api.folders().then(applyFolders, () => {}).finally(() => {
  if (!S.screen) $('app').hidden = false;
  poll();
});
