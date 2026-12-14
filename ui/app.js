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
  if (S.picks.size) return false;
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
  picks: new Set(),    // ids of picked albums, tracks, episodes and books
  plan: null,          // the last /api/copy/plan, for the picks in planFor
  planFor: '',
  planError: '',
  copy: null,          // the copy the tray shows (the last /api/copy), until Close
  cancelling: false,
  problems: new Map(), // what failed -> the error's text: one line each
  folds: new Map(),    // kind -> whether its watch section is open, once the user chose
};
const plugged = () => !!(S.status && S.status.watch.state === 'plugged_in');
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

// A full watch holds hundreds of files: a kind with more than this many is
// folded to its count until opened. A section the user opened or folded
// stays so.
const FOLD_OVER = 30;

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

function watchRow(f) {
  const by = f.kind === 'music' ? [f.artist, f.album] : [f.album || f.artist];
  const sub = by.filter(Boolean).map(esc).concat(f.in_library ? [] : ['not in the library']).join(' · ');
  return `<div class="row"><span class="nopick"><span class="t">${esc(f.title || fileName(f.path))}</span><span class="sub">${sub || '&nbsp;'}</span></span>
    <span class="meta">${size(f.size)}</span></div>`;
}

/** A playlist on the watch: its name and number of tracks, and whether
 * another tool put it there. */
function watchListRow(l) {
  const sub = (l.readable ? [plural(l.tracks, 'track', 'tracks')] : ['cannot be read'])
    .concat(l.ours ? [] : ['not put there by this tool']).join(' · ');
  return `<div class="row wlist"><span class="nopick"><span class="t">${esc(l.name)}</span><span class="sub">${esc(sub)}</span></span></div>`;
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
      const open = S.folds.has(kind) ? S.folds.get(kind) : list.length <= FOLD_OVER;
      html += `<hr class="sep"><details data-kind="${kind}"${open ? ' open' : ''}>
        <summary class="label" data-act="fold" data-value="${kind}">${KIND_LABEL[kind]} <span>· ${list.length}</span></summary>
        <div class="list wl">${list.map(watchRow).join('')}</div></details>`;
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
        `<button class="opt" data-act="filter" data-group="${f.group}" data-value="${value}" aria-pressed="${S.filters[f.group] === value}"${f.off && f.off() ? ' disabled' : ''}>${name}</button>`).join('')}`);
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
  const locked = placed === 'yes' || inPickedAlbum || copying();
  const picked = S.picks.has(u.id) || inPickedAlbum;
  return `<div class="row${r.child ? ' child' : ''}${picked ? ' picked' : ''}${locked ? ' onw' : ''}" role="listitem">
    <button class="pick" data-act="pick" data-id="${esc(u.id || '')}" aria-pressed="${picked}"${locked || r.type === 'foreign' ? ' disabled' : ''}>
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

const PLAN_DEBOUNCE_MS = 120;
let planTimer = 0, planAsked = 0;
/** Asks for the plan of the picks, lightly debounced: a quick run of clicks sends one. */
function askPlan() {
  clearTimeout(planTimer);
  S.planError = '';
  if (S.picks.size && plugged()) {
    planTimer = setTimeout(async () => {
      const key = picksKey(), mine = ++planAsked;
      try {
        const plan = await api.plan(JSON.parse(key));
        if (mine === planAsked) { S.plan = plan; S.planFor = key; }
      } catch (e) {
        if (mine === planAsked) S.planError = e.message;
      }
      renderTray();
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

// A copy shows in the tray from its start until Close: each picked item
// with its step, the total as a level bar, then the result.
const copying = () => !!(S.copy && S.copy.state === 'running');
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

function renderTray() {
  const c = S.copy;
  if (c) {
    // The result above its buttons: Retry on the left, Close on the right.
    $('tray').classList.toggle('over', c.state !== 'running');
    draw($('tray-copy'), copyView(c));
    const failed = c.items.some(i => i.step === 'failed');
    draw($('tray-notes'), copyLine(c) + (failed && !plugged() ? '<p class="note">Plug in the watch, then retry.</p>' : ''));
    draw($('tray-line'), '');
    draw($('tray-acts'), copyActs(c));
    draw($('tray-marks'), '');
    return;
  }
  $('tray').classList.remove('over');
  const {html, off} = planLine();
  draw($('tray-copy'), '');
  draw($('tray-notes'), currentPlan() ? planNotes(currentPlan()) : '');
  draw($('tray-line'), html);
  draw($('tray-acts'), `${S.picks.size ? '<button class="btn plain" data-act="clear">Clear</button>' : ''}
    <button class="btn" data-act="copy"${off ? ' disabled' : ''}>Copy to the watch</button>`);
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
  if (wasRunning !== copying()) renderList();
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

/** Picks or unpicks one unit, and shows it on its row and in the tray. */
function togglePick(id) {
  if (copying()) return;
  if (S.copy) S.copy = null; // a new pick closes the result of the last copy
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
}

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
const PROBLEM_WORDS = {status: 'The app does not answer', copy: 'Cannot follow the copy', action: 'That did not work'};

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
  filter(b) {
    S.filters[b.dataset.group] = b.dataset.value;
    if (!hasListening()) S.filters.listening = 'any';
    renderFilters();
    return loadLibrary();
  },
  clear() {
    S.picks.clear();
    renderList();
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
  async step(b) {
    const {id, listening} = await api.step(b.dataset.id);
    await showListening({[id]: listening});
  },
  fold(b) {
    // The click opens or folds the section after this.
    S.folds.set(b.dataset.value, !b.parentElement.open);
  },
  async mark(b) {
    const body = await api.setListening(listenedPicks(), b.dataset.value);
    await showListening(body.listening);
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
