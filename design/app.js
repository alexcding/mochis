{
const $ = (q, el = document) => el.querySelector(q);
const esc = t => String(t).replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);

/* Faces */
const SHAPES = ['circle', 'triangle', 'diamond', 'squircle', 'capsule', 'hexagon', 'pebble', 'cloud', 'droplet', 'ghost', 'spark', 'pentagon', 'octopus', 'flower'];
// name: [swatch, message bubble, button]
const COLORS = { ink: ['#000', '#1c1c1c'], brown: ['#96663a', '#86592e', '#9d6937'], red: ['#ea1d3c', '#c82532', '#e72e3b'], orange: ['#f05014', '#d2550a', '#ee620d'], amber: ['#ee8a12', '#c2730b', '#da830e'], green: ['#1fcf5f', '#0d9655', '#10ab61'], turquoise: ['#17c29a', '#0d9381', '#10a693'], blue: ['#2079fa', '#126fd4', '#1680f3'], purple: ['#7c3ff2', '#7442d1', '#8351e4'], pink: ['#ec108e', '#c82779', '#e52f8b'], gray: ['#8a8a8a', '#1c1c1c'] };
const INKS = Object.keys(COLORS);
const dark = () => document.documentElement.dataset.theme === 'dark';
// Where each shape's eyes sit, and how far they travel across and up, in body radii.
const EYES = [[0, .74, .68], [.09, .51, .51], [0, .64, .57], [0, .74, .68], [0, .74, .52], [0, .74, .68], [0, .74, .68], [0, .67, .61], [.06, .57, .53], [-.05, .67, .64], [0, .45, .41], [.04, .69, .63], [-.06, .61, .62], [.01, .4, .35]];
const START = performance.now();
function face(b, size, mood = '') {
  if (b.members) { const [x, y] = b.members.map(bot); return `<span class="pair" style="--s:${size}px;--p:${size}px">${face(x, 1)}${face(y, 1)}</span>`; }
  const night = b.color === 'ink' && dark(), row = night ? 11 : INKS.indexOf(b.color), n = SHAPES.indexOf(b.shape);
  const [low, across, up] = EYES[n], own = size === 1 ? '' : `--s:${size}px;`;
  // Each bot has its own place in the loop, and keeps it when the page is drawn again.
  const late = -((performance.now() - START) / 1000 + [...(b.id || b.shape)].reduce((h, c) => h * 31 + c.charCodeAt(0), 7) % 76 / 10);
  return `<span class="face ${mood}" style="${own}--x:${n / 13 * 100}%;--y:${row / 11 * 100}%;--ex:${(across * 9.32).toFixed(1)}%;--low:${(low * 45.25).toFixed(1)}%;--up:${(up * 45.25).toFixed(1)}%;--eye:${night ? '#1c1c1c' : '#fff'};--late:${late.toFixed(2)}s;--aside:${[0, 1, 4, 6, 8].includes(n) ? 1 : .45}"><i></i></span>`;
}

/* Icons, on a 16 px grid */
const PATHS = {
  side: '<rect x="2" y="3" width="12" height="10" rx="2.5"/><path d="M6 3v10"/>', search: '<circle cx="7" cy="7" r="4.4"/><path d="m10.4 10.4 3.2 3.2"/>', plus: '<path d="M8 2.8v10.4M2.8 8h10.4"/>',
  x: '<path d="m3.8 3.8 8.4 8.4m0-8.4-8.4 8.4"/>', gear: '<path d="M8 1.8 13.4 4.9v6.2L8 14.2 2.6 11.1V4.9Z"/><circle cx="8" cy="8" r="2.1"/>', down: '<path d="m4 6.2 4 4 4-4"/>', right: '<path d="m6.2 4 4 4-4 4"/>', left: '<path d="M9.8 4l-4 4 4 4"/>',
  cloud: '<path d="M5 12.4H4.6Q2 12.2 2 9.9Q2 7.8 4.1 7.4Q4.5 3.9 8 3.9Q11.2 3.9 11.8 6.9Q14 7.2 14 9.6Q14 12.2 11.4 12.4H11M8 13.2V8.4M6 10.2L8 8.2L10 10.2"/>',
  phone: '<rect x="4.4" y="1.8" width="7.2" height="12.4" rx="1.8"/><path d="M7.2 12h1.6"/>', mic: '<rect x="6" y="2" width="4" height="7.4" rx="2"/><path d="M3.6 7.6a4.4 4.4 0 0 0 8.8 0M8 12v2"/>', mute: '<rect x="6" y="2" width="4" height="7.4" rx="2"/><path d="M3.6 7.6a4.4 4.4 0 0 0 8.8 0M8 12v2M2.5 2.5l11 11"/>', wave: '<path d="M2.5 6.6v2.8M5.3 4.2v7.6M8 2.6v10.8M10.7 4.8v6.4M13.5 6.6v2.8"/>',
  up: '<path d="M8 13V3.4M3.8 7.4 8 3.2l4.2 4.2"/>', arrow: '<path d="M8 3v9.6M3.8 8.6 8 12.8l4.2-4.2"/>', stop: '<rect x="4.4" y="4.4" width="7.2" height="7.2" rx="1.6" fill="currentColor"/>', smile: '<circle cx="8" cy="8" r="5.8"/><path d="M5.6 9.4a2.8 2.8 0 0 0 4.8 0M6 6.3v.4M10 6.3v.4"/>',
  reply: '<path d="M6 3.4 2.6 6.8 6 10.2M2.8 6.8h6.4a4 4 0 0 1 4 4v1.6"/>', more: '<path d="M3.4 8h.01M8 8h.01M12.6 8h.01" stroke-width="2"/>', clock: '<circle cx="8" cy="8" r="5.8"/><path d="M8 4.8V8l2 1.4"/>', star: '<path d="m8 2.2 1.8 3.7 4 .6-2.9 2.8.7 4L8 11.4l-3.6 1.9.7-4L2.2 6.5l4-.6Z"/>',
  pin: '<path d="M5.4 2.4h5.2l-.7 4.2 2 2.3H4.1l2-2.3ZM8 8.9v4.7"/>', hide: '<path d="M1.8 8S4 4 8 4s6.2 4 6.2 4-2.2 4-6.2 4-6.2-4-6.2-4Z"/><path d="m3 13 10-10"/>', trash: '<path d="M2.8 4.4h10.4M6 4.2V2.6h4v1.6M4.2 4.6l.6 8.8h6.4l.6-8.8"/>', pen: '<path d="m10.8 2.8 2.4 2.4-7.8 7.8-3 .6.6-3Z"/>', copy: '<rect x="5.4" y="5.4" width="8" height="8" rx="2"/><path d="M10.6 3.4a1.6 1.6 0 0 0-1.4-.9H4.2a1.7 1.7 0 0 0-1.7 1.7v5a1.6 1.6 0 0 0 .9 1.4"/>',
  folder: '<path d="M2 12.4V4.2h4l1.4 1.6H14v6.6ZM8 7.6v3M6.5 9.1h3"/>', move: '<path d="M2 12.4V4.2h4l1.4 1.6H14v6.6Z"/>', people: '<circle cx="6" cy="5.4" r="2.4"/><path d="M1.8 13c0-2.4 1.8-3.8 4.2-3.8s4.2 1.4 4.2 3.8M10.6 3.4a2.2 2.2 0 0 1 0 4M12 9.6c1.4.5 2.2 1.7 2.2 3.4"/>', bot: '<rect x="2.6" y="5" width="10.8" height="8" rx="2.4"/><path d="M8 5V2.6M6 8.4v1.2M10 8.4v1.2"/>',
  chart: '<path d="M3 9.4V13M8 3v10M13 6.4V13"/>', shield: '<path d="M8 1.9 13 3.8v3.9c0 3-2 5.1-5 6.3-3-1.2-5-3.3-5-6.3V3.8ZM5.8 7.9l1.6 1.6 2.9-3"/>', keys: '<rect x="1.8" y="4" width="12.4" height="8" rx="2"/><path d="M4.4 6.8h.01M7 6.8h.01M9.6 6.8h.01M5.4 9.4h5.2"/>', info: '<circle cx="8" cy="8" r="5.8"/><path d="M8 7.4v3.4M8 5.2v.1"/>', check: '<path d="m3.6 8.4 3 3 5.8-6.4"/>', tool: '<path d="M4 4.6 7.4 8 4 11.4M8.6 11.6H12"/>',
  end: '<path d="M2.2 9.8C2.2 7.4 4.8 6 8 6s5.8 1.4 5.8 3.8c0 .8-.4 1.2-1.1 1.1l-1.7-.3c-.5-.1-.8-.4-.8-.9V8.6a8 8 0 0 0-4.4 0v1.1c0 .5-.3.8-.8.9l-1.7.3c-.7.1-1.1-.3-1.1-1.1Z" fill="currentColor"/>', play: '<path d="M5.4 3.6v8.8L12.4 8Z"/>', cc: '<rect x="2" y="3.4" width="12" height="8.4" rx="2.4"/><path d="M5 7.6h.01M8 7.6h.01M11 7.6h.01" stroke-width="1.8"/>', file: '<path d="M4 2.2h5l3 3v8.6H4ZM6.2 7.6h3.6M6.2 10h3.6"/>', cursor: '<path d="m3.4 2.8 9.4 4-4 1.6-1.6 4Z"/>', book: '<path d="M3 3h4.2L8 4l.8-1H13v9.4H8.8L8 13.2l-.8-.8H3ZM8 4v9"/>', bell: '<path d="M4 11V7.2a4 4 0 0 1 8 0V11l1 1.2H3ZM6.8 14h2.4"/>',
};
const icon = (n, s = 16) => `<svg width="${s}" height="${s}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${PATHS[n]}</svg>`;
const round = (n, label, act, cls = '') => `<button class="round ${cls}" type="button" aria-label="${label}" title="${label}" data-do="${act}">${icon(n)}</button>`;

/* Sample data */
const bots = [
  { id: 'scout', name: 'Scout', shape: 'pentagon', color: 'blue', pinned: true, last: 'Three flights under $240, all direct.' },
  { id: 'ledger', name: 'Ledger', shape: 'droplet', color: 'gray', pinned: true, last: 'November is done. Two receipts missing.' },
  { id: 'pepper', name: 'Pepper', shape: 'triangle', color: 'orange', pinned: true, last: 'Shopping list is ready for Saturday.' },
  { id: 'trip', name: 'Lisbon trip', members: ['scout', 'ledger'], pinned: true, last: 'Ledger: that leaves $410 for food.' },
  { id: 'june', name: 'June', shape: 'flower', color: 'green', part: 0, last: 'The launch post is ready to read.', about: 'Writes and edits posts. Short sentences, no hype.' },
  { id: 'marlow', name: 'Marlow', shape: 'cloud', color: 'ink', part: 0, last: 'Sorted 14 emails. Two need you.', unread: true },
  { id: 'patch', name: 'Patch', shape: 'hexagon', color: 'purple', part: 1, last: 'All 48 tests pass on the new branch.' },
  { id: 'rivet', name: 'Rivet', shape: 'pentagon', color: 'red', part: 1, last: 'The build takes 40 seconds less now.' },
  { id: 'basil', name: 'Basil', shape: 'capsule', color: 'pink', part: 2, last: 'Watered on Tuesday, next on Friday.' },
  { id: 'atlas', name: 'Atlas', shape: 'spark', color: 'turquoise', hidden: true, last: 'Archive finished.' },
];
const sections = [{ name: 'Writing' }, { name: 'Code' }, { name: 'Home' }, { name: 'Ideas' }];
const bot = id => bots.find(b => b.id === id);
const routines = [
  { name: 'Morning summary', when: 'Every weekday at 8:00 AM', on: true }, { name: 'Check the blog for typos', when: 'Every day around 6:00 PM', on: true }, { name: 'Weekly numbers', when: 'Mondays at 9:30 AM', on: false },
];
const files = [['launch-post.md', '#b9b9b9', '2h'], ['photos.zip', '#c9c9c9', '1d'], ['signups.csv', '#22c55e', '3d'], ['outline.md', '#b9b9b9', '5d'], ['cover-1600.png', '#2079fa', '6d']];
const HI = { text: ['Hi, I’m June. I write and edit. Before we start, one thing would help me.'] };
const Q = { ask: 'What should I help with first?', opts: ['Draft new posts', 'Edit what I write', 'Plan a schedule', 'Just look around'], picked: [] };
const chats = {
  june: [
    { when: 'Today 9:12 AM' }, HI, { ...Q, picked: [1], done: true },
    { mine: true, text: ['Here is the launch post. Can you tighten it?'], file: 'launch-post.md' },
    { text: ['On it. I’ll read it once as a new reader first.'], join: true },
    { text: ['Done, it’s 210 words shorter. What changed:', ['The first line now says what the app does.', 'Three paragraphs about history became one.', 'The price moved above the pictures.'], 'I left your closing line alone. It’s the best part.'], react: '❤️' },
    { mine: true, text: ['Ask @patch if the numbers are still right'] },
    { text: ['@patch says yes: 48 tests, and startup takes 0.4 seconds.'] },
  ],
  trip: [
    { when: 'Today 10:40 AM' }, { mine: true, text: ['Can we do Lisbon for under $1,500?'] },
    { by: 'scout', text: ['Flights are $236 each way if you leave on a Tuesday.'] },
    { by: 'ledger', text: ['With four nights at $155, that leaves $410 for food and trams.'] },
  ],
};
const VOICES = [['Birch', 'Calm and low'], ['Clover', 'Bright and quick'], ['Harbor', 'Warm and slow'], ['Lumen', 'Clear and even'], ['Moss', 'Soft and close'], ['Tinder', 'Lively and sharp']];

/* What is on screen */
const s = { chat: 'june', tab: 'Activity', info: true, rail: false, layer: null, call: null, voices: false, voice: 'Birch', find: false, thread: false, busy: '', desk: '', pane: 'General', form: null, hiddenOpen: false, drafts: {} };
const SCREENS = {
  chat: ['Chat', {}], question: ['Question', { log: [{ when: 'Today 9:12 AM' }, HI, { ...Q }] }],
  several: ['Pick several', { log: [{ when: 'Today 9:12 AM' }, HI, { ask: 'Where should the post go?', many: true, opts: ['Blog', 'Newsletter', 'Forum', 'Team page'], picked: [0, 1] }] }],
  approval: ['Approval', { chat: 'patch', log: [{ when: 'Today 11:03 AM' }, { mine: true, text: ['Get the new branch ready'] }, { text: ['Tests pass. I’d like to push it so you can review.'] }, { approve: 'git push origin faster-start', why: 'Runs a command on this Mac' }] }],
  working: ['Working', { log: [{ when: 'Today 9:12 AM' }, { mine: true, text: ['Write a short version for the newsletter'] }], busy: 'Reading launch-post.md' }],
  group: ['Group', { chat: 'trip', tab: 'Members' }], library: ['Library', { tab: 'Library' }], faces: ['Faces only', { rail: true }],
  'new-bot': ['New bot', { layer: 'new' }], 'new-group': ['New group', { layer: 'group' }], 'bot-menu': ['Bot menu', { layer: 'bot', at: 'marlow' }], 'section-menu': ['Section menu', { layer: 'section', at: 1 }], 'user-menu': ['Main menu', { layer: 'user' }],
  search: ['Search', { layer: 'search' }], general: ['Settings', { layer: 'settings', pane: 'General' }], permissions: ['Permissions', { layer: 'settings', pane: 'Permissions' }],
  'menu-bar': ['Menu bar', { desk: 'menu' }], point: ['Point and Chat', { desk: 'point' }],
  voice: ['Voice chat', { call: { cc: true, mute: false } }], thread: ['Thread', { thread: true }], find: ['Find in chat', { find: true }],
  voices: ['Voices', { call: { cc: false, mute: false }, voices: true }, 1],
};
const start = structuredClone(chats);
let timers = [];
function go(name) {
  if (!SCREENS[name]) name = 'chat';
  timers.forEach(clearTimeout); timers = [];
  const { log, ...set } = structuredClone(SCREENS[name][1]);
  Object.assign(s, { chat: 'june', tab: 'Activity', info: true, rail: false, layer: null, call: null, voices: false, find: false, thread: false, busy: '', desk: '', form: null, at: null, spot: null, screen: name }, set);
  if (s.layer === 'new') s.form = { name: '', shape: 'flower', color: 'pink' };
  if (s.layer === 'group') s.form = { name: '', picks: ['june', 'patch'] };
  chats[s.chat] = log || structuredClone(start[s.chat]) || log2(s.chat);
  draw('end');
}
const log2 = id => [{ when: 'Today' }, { text: [bot(id).last] }];

/* Pieces */
const words = t => esc(t).replace(/@(\w+)/g, (m, id) => { const b = bots.find(b => b.id === id.toLowerCase()); return b ? `<span class="at">${face(b, 16)}${esc(b.name)}</span>` : m; });
const say = parts => parts.map(p => Array.isArray(p) ? `<ul>${p.map(l => `<li>${words(l)}</li>`).join('')}</ul>` : `<p>${words(p)}</p>`).join('');
function side() {
  const row = b => `<button class="row ${b.id === s.chat ? 'on' : ''}" type="button" draggable="true" data-do="open" data-bot="${b.id}">${face(b, 38, b.id === s.chat && s.busy ? 'work' : '')}<div class="grow"><b class="cut">${esc(b.name)}</b><small class="cut">${esc(b.last)}</small></div>${b.unread ? '<i class="dot" title="Unread"></i>' : ''}</button>`;
  const shown = bots.filter(b => !b.hidden), loose = shown.filter(b => !b.pinned && b.part == null), hidden = bots.filter(b => b.hidden);
  return `<div class="bar"><div class="lights"><i></i><i></i><i></i></div><span class="grow"></span>${round('side', 'Show only faces', 'rail', 'bare')}${round('search', 'Search', 'search')}${round('plus', 'New bot', 'new')}</div>
  <div class="list"><div class="pins" data-drop="pin">${shown.filter(b => b.pinned).map(b => `<button class="pin ${b.id === s.chat ? 'on' : ''}" type="button" draggable="true" data-do="open" data-bot="${b.id}">${face(b, 60)}<span class="cut">${esc(b.name)}</span></button>`).join('')}</div>
  ${sections.map((c, i) => `<div data-drop="${i}"><button class="sect ${c.shut ? 'shut' : ''}" type="button" data-do="fold" data-section="${i}" aria-expanded="${!c.shut}"><span class="grow cut">${esc(c.name)}</span>${icon('down', 14)}</button>${c.shut ? '' : shown.filter(b => !b.pinned && b.part === i).map(row).join('') || '<div class="drop">Drag bots here</div>'}</div>`).join('')}
  ${loose.length ? `<div data-drop="none"><button class="sect" type="button"><span class="grow">Ungrouped</span></button>${loose.map(row).join('')}</div>` : ''}
  ${hidden.length ? `<button class="sect" type="button" data-do="hidden" aria-expanded="${s.hiddenOpen}"><span class="grow">Hidden bots</span>${hidden.length}</button>${s.hiddenOpen ? hidden.map(row).join('') : ''}` : ''}</div>
  <div class="tray">${round('side', 'Show names', 'rail', 'bare')}${round('plus', 'New bot', 'new', 'bare')}${round('search', 'Search', 'search', 'bare')}${round('gear', 'Settings', 'pane:General', 'bare')}</div>
  <div class="me"><button type="button" data-do="user" aria-label="Usage and settings"><span class="mono">AK</span><span class="grow cut">Alex Kim</span></button>${round('gear', 'Settings', 'pane:General')}</div>`;
}
function card(m, i) {
  if (m.approve) return `<div class="ask"><h3>Can I run this?<small>${esc(m.why)}</small></h3><pre>${esc(m.approve)}</pre>${m.answer ? `<div class="foot"><small>${m.answer}</small></div>` : `<div class="foot"><span class="grow"></span><button class="pill low" type="button" data-do="allow" data-i="${i}" data-v="Not allowed">Don’t allow</button><button class="pill low" type="button" data-do="allow" data-i="${i}" data-v="Always allowed for this bot">Always allow</button><button class="pill low solid" type="button" data-do="allow" data-i="${i}" data-v="Allowed once">Allow once</button></div>`}</div>`;
  const letter = n => 'ABCDEFGH'[n];
  if (m.done) return `<div class="ask done"><h3>${esc(m.ask)}</h3>${m.picked.map(n => `<div class="opt on"><i>${letter(n)}</i>${esc(m.opts[n])}</div>`).join('') || `<div class="opt on"><i>${icon('pen', 13)}</i>${esc(m.own)}</div>`}</div>`;
  return `<div class="ask"><h3>${esc(m.ask)}${m.many ? '<small>Pick any that fit</small>' : ''}</h3>${m.opts.map((o, n) => `<button class="opt ${m.picked.includes(n) ? 'on' : ''}" type="button" ${m.many ? `aria-pressed="${m.picked.includes(n)}"` : ''} data-do="pick" data-i="${i}" data-n="${n}"><i>${m.many && m.picked.includes(n) ? icon('check', 14) : letter(n)}</i>${esc(o)}</button>`).join('')}<label class="opt"><i>${icon('pen', 13)}</i><input id="own" placeholder="Something else" aria-label="Something else" data-i="${i}"></label>${m.many ? `<div class="foot"><small>${m.picked.length} picked</small><button class="pill low solid" type="button" data-do="submit" data-i="${i}" ${m.picked.length ? '' : 'disabled'}>Send</button></div>` : ''}</div>`;
}
function line(m, i, log) {
  if (m.when) return `<div class="when">${m.when}</div>`;
  if (m.ask || m.approve) return card(m, i);
  const who = m.by && bot(m.by), prev = log[i - 1], next = prev && prev.text && !prev.mine === !m.mine && prev.by === m.by;
  const after = log[i + 1], last = !(after && after.text && !after.mine && after.by === m.by);
  const tools = `<div class="tools"><button type="button" aria-label="Add reaction" data-do="react" data-i="${i}">${icon('smile')}</button><button type="button" aria-label="Reply" data-do="focus">${icon('reply')}</button><button type="button" aria-label="More" data-do="more">${icon('more')}</button></div>`;
  return `${who && !next ? `<div class="from">${who.name}</div>` : ''}<div class="line ${m.mine ? 'mine' : ''} ${next ? 'next' : ''}" ${who && !next ? 'style="margin-top:14px"' : ''}>${who ? last ? face(who, 20) : '<span class="gap"></span>' : ''}<div class="bubble ${m.join ? 'join' : ''}">${m.file ? `<p class="at">${icon('file')}<span>${m.file}</span></p>` : ''}${say(m.text)}</div>${tools}</div>${m.react ? `<span class="react">${m.react}</span>` : ''}${s.thread && m.react ? '<button class="link" type="button" data-do="thread">2 replies</button>' : ''}`;
}
function chat() {
  const b = bot(s.chat), log = chats[s.chat], c = s.call;
  const waves = [4, 6, 5, 9, 14, 20, 24, 18, 26, 22, 15, 20, 12, 17, 9, 12, 7, 5, 8, 4].map((h, i) => `<i style="--h:${h}px;--d:${-i * .13}s"></i>`).join('');
  return `<div class="left">${round('left', 'Back to bots', 'back')}</div><button class="title" type="button" data-do="info">${b.members ? `${face(b, 26)}<span>${esc(b.name)}<span class="chips">${b.members.map(m => `<small>${esc(bot(m).name)}</small>`).join('')}</span></span>` : `${face(b, 24)}<span class="cut">${esc(b.name)}</span>`}</button>
  ${s.find ? `<div class="find">${icon('search', 14)}<input id="needle" value="post" aria-label="Find in chat"><small id="hits"></small>${round('down', 'Next', 'none', 'bare')}${round('x', 'Close', 'find', 'bare')}</div>` : ''}
  <div class="log" id="log"><div class="col">${log.map(line).join('')}${s.busy ? `<div class="status" role="status">${face(b, 26, 'work')}<span class="shine">${esc(s.busy)}</span></div>` : ''}</div></div>
  <div class="box" style="position:relative">${s.voices ? voices() : ''}${c ? `<div class="call">${face(b, 22, 'listen')}<div class="waves">${waves}</div><span class="clock">0:14</span><span class="grow"></span>${round('gear', 'Voice', 'voices', 'small')}${round('cc', 'Captions', 'cc', 'small')}${round(c.mute ? 'mute' : 'mic', c.mute ? 'Unmute' : 'Mute', 'mute', 'small')}<button class="round small" style="background:var(--danger);color:#fff" type="button" aria-label="Hang up" title="Hang up" data-do="hang">${icon('end')}</button></div>${c.cc ? '<div class="says">The post is ready. Want me to read it to you?</div>' : ''}` : ''}
  <div class="type">${round('plus', 'Add a file', 'none', 'small')}<textarea id="text" rows="1" placeholder="Message ${esc(b.name)}" aria-label="Message">${esc(s.drafts[s.chat] || '')}</textarea>${s.busy ? round('stop', 'Stop', 'stop', 'small send') : `${round('mic', 'Dictate', 'none', 'small')}${round('wave', 'Voice chat', 'none', 'small send talk')}${round('up', 'Send', 'send', 'small send words')}`}</div></div>`;
}
const voices = () => `<div class="voices"><div><span>Speed</span><input type="range" min="0.5" max="2" step="0.25" value="1" id="speed" aria-label="Speed"><span id="rate">1.0x</span></div><div class="grid">${VOICES.map(([n, d]) => `<button type="button" aria-pressed="${n === s.voice}" data-do="voice" data-v="${n}">${icon('play', 14)}<span>${n}</span><small>${d}</small></button>`).join('')}</div><div><span class="grow">Language</span><button class="choice" type="button">Automatic ${icon('down', 12)}</button></div></div>`;
function info() {
  const b = bot(s.chat);
  if (s.thread) return `<div class="bar"><b style="font-weight:500;padding-left:6px">Thread</b>${round('x', 'Close thread', 'thread')}</div><div class="thread"><div class="line"><div class="bubble">Done, it’s 210 words shorter.</div></div><div class="when">2 replies</div><div class="line mine"><div class="bubble">Is the price still right?</div></div><div class="line"><div class="bubble">Yes. It matches the page from this morning.</div></div><div class="box"><div class="type">${round('plus', 'Add a file', 'none', 'small')}<textarea rows="1" placeholder="Reply" aria-label="Reply"></textarea>${round('up', 'Send', 'none', 'small send')}</div></div></div>`;
  const at = b.members ? (s.tab === 'Members' ? s.tab : 'Details') : s.tab === 'Library' ? s.tab : 'Activity';
  const tab = n => `<button type="button" role="tab" aria-selected="${at === n}" data-do="tab" data-v="${n}">${n}</button>`;
  const activity = `<h3>About</h3><div class="panel"><div class="item"><textarea id="about" placeholder="Add a description" aria-label="About" style="${b.about ? 'height:40px' : ''}">${esc(b.about || '')}</textarea></div></div>
    ${routines.length ? '' : `<h3>Suggested<button type="button" data-do="none">Hide</button></h3><div class="panel"><button class="item" type="button" data-do="none">${icon('clock', 18)}<span class="grow">Create a routine</span></button></div>`}<h3>Routines<button type="button" data-do="none">New</button></h3><div class="panel">${routines.map((r, i) => `<div class="item tall hov">${icon('clock')}<div class="grow"><b class="cut">${r.name}</b><small class="cut">${r.when}</small></div><button class="switch" type="button" role="switch" aria-checked="${r.on}" aria-label="${r.name}" data-do="routine" data-i="${i}"></button></div>`).join('')}</div>
  ${b.members ? '' : `<h3>Computer</h3><div class="panel"><button class="item tall" type="button" data-do="none"><div class="grow"><b>${esc(b.name)}’s computer</b><small>Asleep</small></div><span class="screen">${face(b, 24, 'front asleep')}<em>z</em></span></button></div><h3>Voice chat</h3><div class="panel"><div class="item"><span class="grow">Voice</span>${choice('Automatic')}</div></div>`}`;
  const people = b.members && `<div style="padding:20px 16px 0">${b.members.map(bot).map(m => `<button class="item" style="min-height:40px" type="button" data-do="open" data-bot="${m.id}">${face(m, 30)}<span class="grow">${esc(m.name)}</span></button>`).join('')}<button class="item" type="button" data-do="none">${icon('plus')}<span class="grow">Add member</span></button></div>`;
  const library = `<div class="field">${icon('search')}<input id="files" placeholder="Search" aria-label="Search files"></div><div class="panel" style="margin-top:14px" id="shelf">${shelf('')}</div>`;
  return `<div class="bar">${round('gear', 'Bot settings', 'none')}${round('x', 'Close details', 'info')}</div><div class="who">${face(b, 66)}<h2>${esc(b.name)}</h2><div class="tabs" role="tablist">${b.members ? tab('Details') + tab('Members') : tab('Activity') + tab('Library')}</div></div>${at === 'Members' ? people : at === 'Library' ? library : activity}<div style="height:24px"></div>`;
}
const shelf = q => files.filter(f => f[0].includes(q.toLowerCase())).map(([n, k, age]) => `<div class="item hov"><span class="kind" style="--k:${k}"></span><span class="grow cut">${n}</span><span class="age">${age}</span><button class="act" type="button" aria-label="More">${icon('more')}</button><button class="act" type="button" aria-label="Star">${icon('star')}</button></div>`).join('') || '<div class="item">No files found</div>';

/* Menus, dialogs, settings */
const entry = (n, t, act = 'close', x = '') => `<button type="button" role="menuitem" data-do="${act}" ${x.startsWith('red') ? 'class="red"' : ''}>${icon(n)}<span class="grow">${t}</span>${x && x !== 'red' ? `<small>${x}</small>` : ''}</button>`;
const swap = (on, label) => `<button class="switch" type="button" role="switch" aria-checked="${on}" aria-label="${label}" data-do="flip"></button>`;
const choice = t => `<button class="choice" type="button">${t} ${icon('down', 12)}</button>`;
const set = (t, d, c) => `<div class="set"><div>${t}${d ? `<small>${d}</small>` : ''}</div>${c}</div>`;
// Looks like a code to scan, and holds nothing.
const scan = () => { const at = (x, y) => { for (const [a, b] of [[0, 0], [18, 0], [0, 18]]) { const u = Math.abs(x - a - 3), v = Math.abs(y - b - 3), r = Math.max(u, v); if (r < 5) return r < 2 || r === 3; } return (x * 7 + y * 13 + x * y * 3) % 5 < 2; }; let d = ''; for (let y = 0; y < 25; y++) for (let x = 0; x < 25; x++) if (at(x, y)) d += `M${x} ${y}h1v1h-1z`; return `<svg width="150" height="150" viewBox="-2 -2 29 29" role="img" aria-label="A code to scan with your phone" style="background:#fff;border-radius:10px"><path d="${d}" fill="#000" shape-rendering="crispEdges"/></svg>`; };
const meter = (a, b, n) => set(a, b, `<span class="meter"><i style="width:${n}%"></i></span><span>${n}%</span>`), signed = '<span style="color:var(--ok)">Signed in</span>';
const PANES = {
  General: ['gear', () => `<h3>Appearance</h3><div class="group">${set('Theme', '', choice('Follow system'))}</div><h3>Tools on this Mac</h3><div class="group">${set('Claude', '', signed)}${set('ChatGPT', '', signed)}${set('Gemini', 'gemini --acp · 2 models', round('x', 'Remove', 'none', 'bare'))}<div class="set"><button class="at" type="button">Add a CLI</button></div></div><h3>Claude limits</h3><div class="group">${meter('5-hour limit', 'Starts over at 3:00 PM', 38)}${meter('7-day limit', 'Starts over on Monday', 61)}</div><h3>ChatGPT limits</h3><div class="group">${meter('7-day limit', 'Starts over on Thursday', 12)}</div>`],
  Permissions: ['shield', () => `<h3>Rules answer a bot that asks</h3><div class="group">${set('<span class="at" style="color:var(--warn)">Always ask</span>', 'Leave these to you, even when a rule below allows them', '')}${set('git push', 'Every bot, commands that have this', round('x', 'Remove', 'none', 'bare'))}<div class="set"><button class="at" type="button">Add Rule</button></div></div><h3></h3><div class="group">${set('<span class="at" style="color:var(--ok)">Never ask</span>', 'Allow these right away when a bot asks', '')}${set('cargo test', 'Every bot, commands that start with this', round('x', 'Remove', 'none', 'bare'))}<div class="set"><button class="at" type="button">Add Rule</button></div></div>`],
  Phone: ['phone', () => `<div class="group" style="margin-top:22px">${set('Use Mochis from your phone', 'Your phone’s browser shows your chats, sends messages, and answers questions and requests', swap(true, 'Use Mochis from your phone'))}</div><h3></h3><div class="group"><div class="set" style="align-items:flex-start">${scan()}<div>Add a phone<small>Scan it with your phone’s camera. Your phone has to be on the same Wi-Fi as this Mac.</small><small style="margin-top:8px">The code works once, and only while you can see it here. Show it only to your own phone: whoever scans it can use your bots.</small></div></div></div><h3>Your phones</h3><div class="group">${set('iPhone', 'Added 27 Dec 2026', '<button class="choice" type="button">Remove</button>')}</div>`],
  Backup: ['cloud', () => `<div class="group" style="margin-top:22px">${set('Back up to iCloud Drive', 'Saves your bots, chats, memories, files and routines after they change, at most once an hour', swap(true, 'Back up to iCloud Drive'))}${set('Last backup', 'Today 9:05 AM', '<button class="choice" type="button">Back Up Now</button>')}${set('Recovery code', '<code style="display:block;margin:2px 0;color:var(--ink);font:12px/18px ui-monospace,monospace">7K2M-9QXD-4TRB-0HWE-V3NA-61CJ</code>Another Mac needs it to restore a backup. Keep it somewhere else too, such as your passwords app: without it, nobody can open your backups.', '<button class="choice" type="button">Copy</button>')}</div><h3>Backups in iCloud Drive</h3><div class="group">${[['Mac Studio', 'Today 9:05 AM · 18 MB'], ['Mac Studio', 'Yesterday 4:40 PM · 17 MB'], ['MacBook Air', '20 Dec 3:12 AM · 640 KB']].map(([a, b]) => set(a, b, '<button class="choice" type="button">Restore</button>')).join('')}</div>`],
  Shortcuts: ['keys', () => `<h3>Everywhere</h3><div class="group">${[['Point and Chat', '⌥ Space'], ['Search bots, chats and messages', '⌘ K'], ['New bot', '⌘ N'], ['New group chat', '⇧ ⌘ N'], ['Details', '⇧ ⌘ I'], ['Settings', '⌘ ,'], ['Show only faces', '⌘ B']].map(([a, k]) => set(a, '', `<span>${k.split(' ').map(x => `<kbd>${x}</kbd>`).join(' ')}</span>`)).join('')}</div>`],
  About: ['info', () => `<h3>Mochis</h3><div class="group">${set('OpenBot', 'The engine that runs your bots', '')}${set('Bloub', 'The flat, plush, sticker and matrix avatars, by Jérémy Perret and MeowSora', '')}${set('Inter', 'The font, by Rasmus Andersson and others', '')}${set('Rune', 'The interface toolkit', '')}</div>`],
};
function layer() {
  const f = s.form, shade = '<div class="shade" data-do="close"></div>', spot = s.spot ? `left:${s.spot[0]}px;top:${s.spot[1]}px` : '';
  const dialog = (label, body, cls = 'dialog') => `<div class="shade dim" data-do="close"><div class="${cls}" role="dialog" aria-modal="true" aria-label="${label}">${body}</div></div>`;
  switch (s.layer) {
    case 'new': return dialog('New bot', `<h2>Create new Bot</h2>${round('x', 'Close', 'close', 'bare x')}<div class="big" id="look">${face(f, 90, "front")}</div><label class="cap" for="name">Name</label><input class="line-in" id="name" placeholder="Name your Bot" value="${esc(f.name)}" autocomplete="off"><div class="cap">Avatar</div><div class="looks"><div class="shapes">${SHAPES.map(p => `<button type="button" aria-label="${p}" aria-pressed="${f.shape === p}" data-do="shape" data-v="${p}">${face({ shape: p, color: f.color }, 36)}</button>`).join('')}</div><div class="inks">${INKS.map(c => `<button type="button" style="--c:${COLORS[c][0]}" aria-label="${c}" aria-pressed="${f.color === c}" data-do="ink" data-v="${c}"></button>`).join('')}</div></div><div class="two"><button class="pill" type="button" data-do="close">Cancel</button><button class="pill solid" type="button" id="make" data-do="create" ${f.name.trim() ? '' : 'disabled'}>Create</button></div>`);
    case 'group': return dialog('New group chat', `<h2>New group chat</h2>${round('x', 'Close', 'close', 'bare x')}<label class="cap" for="name">Name</label><input class="line-in" id="name" placeholder="Name your group" value="${esc(f.name)}" autocomplete="off"><div class="cap">Bots</div><div class="panel" style="margin:0;max-height:264px;overflow-y:auto">${bots.filter(b => !b.members && !b.hidden).map(b => `<button class="item ${f.picks.includes(b.id) ? 'on' : ''}" style="min-height:44px" type="button" aria-pressed="${f.picks.includes(b.id)}" data-do="member" data-v="${b.id}">${face(b, 28)}<span class="grow">${esc(b.name)}</span><span class="check">${icon('check', 13)}</span></button>`).join('')}</div><div class="two"><button class="pill" type="button" data-do="close">Cancel</button><button class="pill solid" type="button" id="make" data-do="gather" ${f.name.trim() && f.picks.length > 1 ? '' : 'disabled'}>Create</button></div>`);
    case 'delete': return dialog('Delete bot', `<h2>Delete ${esc(bot(s.at).name)}?</h2><p>Its chat, memory and files on this Mac go too.</p><div class="two"><button class="pill" type="button" data-do="close">Cancel</button><button class="pill red" type="button" data-do="delete">Delete</button></div>`);
    case 'bot': { const b = bot(s.at); return `${shade}<div class="menu" role="menu" style="${spot}">${entry('pin', b.pinned ? 'Unpin' : 'Pin', 'pin')}${entry('move', 'Move to', 'moves', '›')}${entry('gear', 'Bot settings', 'details')}<hr>${entry('copy', 'Copy conversation ID')}${entry('hide', b.hidden ? 'Show in sidebar' : 'Hide from sidebar', 'hide')}<hr>${entry('trash', 'Delete', 'ask-delete', 'red')}</div>`; }
    case 'moves': return `${shade}<div class="menu" role="menu" style="${spot}">${sections.map((c, i) => `<button type="button" role="menuitem" data-do="move" data-section="${i}">${icon('move')}<span class="grow">${esc(c.name)}</span>${bot(s.at).part === i ? icon('check', 14) : ''}</button>`).join('')}<hr>${entry('folder', 'Create section', 'section')}</div>`;
    case 'section': return `${shade}<div class="menu" role="menu" style="${spot}">${s.at == null ? '' : `${entry('pen', 'Rename', 'rename')}${entry('up', 'Move up', 'raise')}${entry('arrow', 'Move down', 'lower')}<hr>${entry('trash', 'Delete', 'drop-section', 'red')}<hr>`}${entry('folder', 'Create section', 'section')}</div>`;
    case 'user': return `${shade}<div class="menu" role="menu" style="left:16px;bottom:66px">${entry('chart', 'Claude', 'pane:General', '61% used')}${entry('chart', 'ChatGPT', 'pane:General', '12% used')}<hr>${entry('gear', 'Settings', 'pane:General')}<hr>${entry('keys', 'Keyboard shortcuts', 'pane:Shortcuts')}${entry('info', 'About Mochis', 'pane:About')}</div>`;
    case 'search': return dialog('Search', `<header>${icon('search')}<input id="jump" placeholder="Search bots, chats, messages..." aria-label="Search" autocomplete="off"></header><div id="found">${found('')}</div>`, 'find-all');
    case 'settings': return dialog('Settings', `<nav aria-label="Settings">${Object.keys(PANES).map(p => `<button type="button" ${p === s.pane ? 'aria-current="page"' : ''} data-do="pane:${p}">${icon(PANES[p][0])}${p}</button>`).join('')}</nav><div><h2>${s.pane}</h2>${PANES[s.pane][1]()}</div>${round('x', 'Close', 'close', 'bare x')}`, 'sheet');
  }
  return '';
}
function found(q) {
  const has = t => t.toLowerCase().includes(q.trim().toLowerCase());
  const b = bots.filter(b => has(b.name)), a = [['plus', 'New bot', 'new'], ['people', 'New group chat', 'group'], ['gear', 'Settings', 'pane:General']].filter(x => has(x[1]));
  return (b.length ? `<div class="cap">Bots</div>${b.map((b, i) => `<button class="item ${i ? '' : 'on'}" type="button" data-do="open" data-bot="${b.id}">${face(b, 34)}<span class="grow">${esc(b.name)}</span></button>`).join('')}` : '') + (a.length ? `<div class="cap">Actions</div>${a.map(x => `<button class="item" type="button" data-do="${x[2]}">${icon(x[0])}<span class="grow">${x[1]}</span></button>`).join('')}` : '') || '<div class="cap">Nothing found</div>';
}
function desk() {
  if (s.desk === 'menu') return `<div class="menubar">${face({ shape: 'flower', color: 'ink' }, 17)}<span>77%</span><span>Tue Dec 29&nbsp; 12:49 PM</span></div><div class="menu" role="menu" style="top:36px;right:130px">${entry('cursor', 'Point and Chat', 'none', '⌥Space')}<hr>${['june', 'patch', 'scout'].map(bot).map(b => `<button type="button" role="menuitem" data-do="open" data-bot="${b.id}">${face(b, 18)}<span class="grow">${b.name}</span></button>`).join('')}<hr>${entry('bot', 'Open Mochis', 'home')}${entry('gear', 'Settings', 'pane:General', '⌘,')}</div>`;
  if (s.desk === 'point') { const b = bot('june'); return `<div class="quick" role="dialog" aria-label="Point and Chat"><div class="head">${face(b, 24)}${b.name}${icon('down', 12)}<span class="grow"></span>${round('x', 'Close', 'home', 'bare')}</div><div class="shot">The part of the screen you marked</div><div class="type" style="--user:${COLORS[b.color][1]};--strong:${COLORS[b.color][2]}">${round('cursor', 'Mark part of the screen', 'none', 'small')}<textarea rows="1" placeholder="Ask about what you see" aria-label="Ask"></textarea>${round('mic', 'Dictate', 'none', 'small')}${round('up', 'Send', 'home', 'small send')}</div></div>`; }
  return '';
}

/* Drawing. Each part is drawn whole, and what you typed is kept */
const drawLayer = () => { $('#layer').innerHTML = layer(); };
function draw(part) {
  const win = $('#win'), b = bot(s.chat), at = $('#log')?.scrollTop, same = win.dataset.chat === s.chat;
  const [, bubble, strong] = COLORS[b.members ? 'ink' : b.color];
  win.style.setProperty('--user', strong || !dark() ? bubble : '#404040');
  win.style.setProperty('--strong', strong || 'var(--solid)');
  win.classList.toggle('no-info', !s.info); win.classList.toggle('rail', s.rail);
  document.body.classList.toggle('away', !!s.desk);
  const y = $('.list')?.scrollTop;
  $('#side').innerHTML = side(); $('.list').scrollTop = y || 0;
  $('#chat').innerHTML = chat(); $('#info').innerHTML = info(); $('#desk').innerHTML = desk();
  $('#log').scrollTop = same && part !== 'end' ? at : 1e6; win.dataset.chat = s.chat;
  place(); drawLayer(); grow($('#text')); if (s.find) mark();
  $('#screens').innerHTML = Object.entries(SCREENS).map(([k, v]) => `${k === 'voices' ? '<span>Not in the app yet:</span>' : ''}<button type="button" data-screen="${k}" ${k === s.screen ? 'aria-current="true"' : ''}>${v[0]}</button>`).join('');
  const here = $('#screens [aria-current]'); if (here) $('#screens').scrollLeft = here.offsetLeft - 60;
}
function place() { // menus opened from the screen list sit beside their row
  if (s.spot || !['bot', 'section'].includes(s.layer)) return;
  const el = s.layer === 'bot' ? $(`[data-bot="${s.at}"]`) : $(`.sect[data-section="${s.at}"]`); if (!el) return;
  const r = el.getBoundingClientRect(), w = $('#win').getBoundingClientRect(); s.spot = [r.left - w.left + 120, r.top - w.top + 22];
}
function mark() {
  const q = $('#needle').value.trim(); let n = 0;
  if (q) for (const p of $('#log').querySelectorAll('p, li, p span')) for (const t of [...p.childNodes]) if (t.nodeType === 3) {
    const i = t.data.toLowerCase().indexOf(q.toLowerCase()); if (i < 0) continue;
    const r = document.createRange(), m = document.createElement('mark'); r.setStart(t, i); r.setEnd(t, i + q.length); r.surroundContents(m); n++;
  }
  $('#hits').textContent = q ? `${n} found` : '';
}
const grow = t => { if (t) { t.style.height = ''; if (t.scrollHeight > 34) t.style.height = t.scrollHeight + 'px'; } };
const close = () => { s.layer = s.form = s.spot = null; };
const later = (ms, f) => timers.push(setTimeout(f, ms));
function answer(id, text) {
  const say = t => { if (s.chat === id) { s.busy = t; draw('end'); } };
  say('Thinking it through'); later(1300, () => say('Writing')); later(2600, () => { s.busy = ''; chats[id].push({ text: [text] }); bot(id).last = text; draw('end'); });
}
function send() {
  const t = $('#text').value.trim(); if (!t || s.busy) return;
  s.drafts[s.chat] = ''; chats[s.chat].push({ mine: true, text: [t] }); answer(s.chat, 'This is a sample chat, so I can only nod along. The real app answers here.');
  $('#text').focus();
}

const acts = {
  none() {}, open(d) { if (s.chat !== d.bot) { timers.forEach(clearTimeout); s.busy = ''; s.call = null; } s.chat = d.bot; s.thread = s.find = false; s.desk = ''; bot(d.bot).unread = false; chats[d.bot] ||= log2(d.bot); close(); $('#win').classList.remove('show-side'); },
  rail() { slide(); s.rail = !s.rail; }, fold(d) { const c = sections[d.section]; c.shut = !c.shut; }, hidden() { s.hiddenOpen = !s.hiddenOpen; }, back() { $('#win').classList.toggle('show-side'); },
  info() { const w = $('#win'); if (innerWidth <= 1080) { w.classList.toggle('show-info'); s.info = true; } else s.info = !s.info; }, tab(d) { s.tab = d.v; }, routine(d) { routines[d.i].on = !routines[d.i].on; },
  search() { s.layer = 'search'; }, new() { s.layer = 'new'; s.form = { name: '', shape: SHAPES[Math.random() * 14 | 0], color: INKS[Math.random() * 11 | 0] }; }, group() { s.layer = 'group'; s.form = { name: '', picks: [] }; }, user() { s.layer = 'user'; }, close,
  shape(d) { s.form.shape = d.v; }, ink(d) { s.form.color = d.v; }, member(d) { const p = s.form.picks; p.includes(d.v) ? p.splice(p.indexOf(d.v), 1) : p.push(d.v); },
  create() { const { name, shape, color } = s.form, id = 'b' + bots.length; bots.push({ id, name: name.trim(), shape, color, last: 'What should I help with first?' }); chats[id] = [{ when: 'Today' }, { text: [`Hi, I’m ${name.trim()}. One question before we start.`] }, { ...structuredClone(Q) }]; s.chat = id; close(); },
  gather() { const { name, picks } = s.form, id = 'b' + bots.length; bots.push({ id, name: name.trim(), members: picks.slice(), last: 'New group' }); chats[id] = [{ when: 'Today' }]; s.chat = id; close(); },
  pin() { const b = bot(s.at); b.pinned = !b.pinned; close(); }, moves() { s.layer = 'moves'; }, move(d) { Object.assign(bot(s.at), { part: +d.section, pinned: false }); close(); }, hide() { const b = bot(s.at); b.hidden = !b.hidden; close(); }, details() { s.chat = s.at; chats[s.at] ||= log2(s.at); s.info = true; close(); },
  'ask-delete'() { s.layer = 'delete'; }, delete() { const id = s.at; bots.splice(bots.indexOf(bot(id)), 1); for (const b of [...bots]) if (b.members?.includes(id)) bots.splice(bots.indexOf(b), 1); if (!bot(s.chat)) { s.chat = bots[0].id; chats[s.chat] ||= log2(s.chat); } close(); },
  section() { sections.push({ name: 'New section' }); if (typeof s.at === 'string') Object.assign(bot(s.at), { part: sections.length - 1, pinned: false }); s.at = sections.length - 1; acts.rename(); },
  rename() { const i = s.at; close(); later(0, () => { const el = $(`.sect[data-section="${i}"] span`); if (!el) return; const f = document.createElement('input'); f.className = 'line-in'; f.value = sections[i].name; f.setAttribute('aria-label', 'Section name'); el.parentElement.replaceWith(f); f.style.cssText = 'width:100%;height:30px;padding:0 8px;margin-top:10px;border-radius:9px;background:var(--card);box-shadow:0 0 0 1px var(--line-3)'; f.focus(); f.select(); let done = false; const save = keep => { if (done) return; done = true; if (keep && f.value.trim()) sections[i].name = f.value.trim(); draw(); }; f.onblur = () => save(true); f.onkeydown = e => { e.stopPropagation(); if (e.key === 'Enter') save(true); if (e.key === 'Escape') save(false); }; }); },
  raise() { shift(-1); }, lower() { shift(1); }, 'drop-section'() { const i = s.at; sections.splice(i, 1); for (const b of bots) if (b.part === i) b.part = null; else if (b.part > i) b.part--; close(); },
  pick(d) { const m = chats[s.chat][d.i], n = +d.n; if (m.many) m.picked.includes(n) ? m.picked.splice(m.picked.indexOf(n), 1) : (m.picked.push(n), m.picked.sort()); else { m.picked = [n]; m.done = true; answer(s.chat, `${m.opts[n]} it is. Send me something to start with.`); } },
  submit(d) { const m = chats[s.chat][d.i]; m.done = true; answer(s.chat, `Got it: ${m.picked.map(n => m.opts[n]).join(', ')}.`); }, allow(d) { chats[s.chat][d.i].answer = d.v; answer(s.chat, d.v.startsWith('Not') ? 'Okay, I left it alone.' : 'Pushed. It’s ready to review.'); },
  react(d) { const m = chats[s.chat][d.i]; m.react = m.react ? '' : '👍'; }, focus() { later(0, () => $('#text').focus()); }, more() {}, send, stop() { timers.forEach(clearTimeout); s.busy = ''; },
  voices() { s.voices = !s.voices; }, voice(d) { s.voice = d.v; }, cc() { s.call.cc = !s.call.cc; }, mute() { s.call.mute = !s.call.mute; }, hang() { s.call = null; s.voices = false; }, thread() { s.thread = !s.thread; }, find() { s.find = !s.find; }, home() { s.desk = ''; }, 
};
// The chat takes its new place at once and slides there. The names fade first, and then the faces come.
function slide() {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches || innerWidth <= 720) return;
  const side = $('#side'), chat = $('#chat'), from = chat.getBoundingClientRect().left, ease = 'cubic-bezier(.22, 1, .36, 1)', old = s.rail ? null : side.cloneNode(true);
  if (old) { old.removeAttribute('id'); old.classList.add('leaving'); old.style.width = side.offsetWidth + 'px'; old.inert = true; }
  requestAnimationFrame(() => {
    const by = from - chat.getBoundingClientRect().left; if (!by) return;
    chat.animate([{ transform: `translateX(${by}px)` }, { transform: 'none' }], { duration: 200, easing: ease });
    if (!old) return;
    side.before(old); old.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 75, easing: 'ease-out', fill: 'forwards' }).finished.then(() => old.remove());
    for (const part of side.children) part.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 125, delay: 75, easing: ease, fill: 'backwards' });
  });
}
function shift(by) { const i = s.at, j = i + by; close(); if (!sections[j]) return; [sections[i], sections[j]] = [sections[j], sections[i]]; for (const b of bots) if (b.part === i) b.part = j; else if (b.part === j) b.part = i; }

/* Input */
document.addEventListener('click', e => {
  const jump = e.target.closest('[data-screen]'); if (jump) { location.hash = jump.dataset.screen; go(jump.dataset.screen); return; }
  const el = e.target.closest('[data-do]'); if (!el) return;
  if (el.classList.contains('shade') && e.target !== el) return;
  const d = el.dataset, act = d.do;
  if (act === 'flip') { el.setAttribute('aria-checked', el.getAttribute('aria-checked') !== 'true'); return; }
  if (act.startsWith('pane:')) { s.desk = ''; s.layer = 'settings'; s.pane = act.slice(5); draw(); return; }
  const was = s.layer; acts[act](d); draw(act === 'send' ? 'end' : '');
  if (s.layer && s.layer !== was) $('#name, #jump')?.focus(); if (act === 'send') $('#text').focus();
});
document.addEventListener('contextmenu', e => {
  const b = e.target.closest('.side [data-bot]'), side = e.target.closest('.side'); if (!side) return;
  e.preventDefault(); const c = e.target.closest('[data-section]'), w = $('#win').getBoundingClientRect();
  s.layer = b ? 'bot' : 'section'; s.at = b ? b.dataset.bot : c ? +c.dataset.section : null;
  s.spot = [Math.min(e.clientX - w.left, w.width - 240), Math.min(e.clientY - w.top, w.height - 230)]; draw();
});
document.addEventListener('input', e => {
  const t = e.target;
  if (t.id === 'text') { s.drafts[s.chat] = t.value; grow(t); }
  if (t.id === 'name') { s.form.name = t.value; $('#make').disabled = !t.value.trim() || s.form.picks?.length < 2; }
  if (t.id === 'jump') $('#found').innerHTML = found(t.value);
  if (t.id === 'files') $('#shelf').innerHTML = shelf(t.value);
  if (t.id === 'about') bot(s.chat).about = t.value;
  if (t.id === 'speed') $('#rate').textContent = (+t.value).toFixed(2).replace(/0$/, '') + 'x';
  if (t.id === 'needle') { for (const m of [...$('#log').querySelectorAll('mark')]) { const p = m.parentNode; m.replaceWith(m.textContent); p.normalize(); } mark(); }
});
document.addEventListener('keydown', e => {
  const cmd = e.metaKey || e.ctrlKey, k = e.key.toLowerCase();
  if (e.isComposing) return;
  if (e.key === 'Escape') { if (s.layer) close(); else if (s.desk) s.desk = ''; else if (s.find) s.find = false; else return; draw(); }
  else if (cmd && k === 'k') { e.preventDefault(); s.layer = 'search'; draw(); $('#jump').focus(); }
  else if (cmd && k === 'b') { e.preventDefault(); acts.rail(); draw(); }
  else if (e.key === 'Enter' && e.target.id === 'text' && !e.shiftKey) { e.preventDefault(); send(); $('#text').focus(); }
  else if (e.key === 'Enter' && e.target.id === 'name') $('#make').click();
  else if (e.key === 'Enter' && e.target.id === 'jump') $('#found .item')?.click();
  else if (e.key === 'Enter' && e.target.id === 'own' && e.target.value.trim()) { const m = chats[s.chat][e.target.dataset.i]; Object.assign(m, { own: e.target.value.trim(), picked: [], done: true }); answer(s.chat, 'Good, I’ll start there.'); }
});
/* The bot under the pointer looks at it, or the open one when it is away from the list, until it rests for 2.5 seconds */
let look, rest;
function watch() {
  for (const f of document.querySelectorAll('.face.watch')) f.classList.remove('watch');
  if (!look || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const at = document.elementFromPoint(...look);
  if (at?.closest('.side')) aim(at.closest('[data-bot]')?.querySelector(':scope > .face'));
  else for (const f of document.querySelectorAll('.side .on > .face, .chat .title .face, .info .face')) aim(f);
}
function aim(f) {
  if (!f || f.matches('.work, .think, .listen, .speak, .front')) return;
  const r = f.getBoundingClientRect(), x = look[0] - r.left - r.width / 2, y = look[1] - r.top - r.height / 2, d = Math.hypot(x, y), a = Math.min(1, d / 240);
  const much = d > 4 ? .75 * a * (2 - a) / d : 0, t = Math.PI / 10; // the face leans by 18 degrees
  f.style.setProperty('--gx', ((x * Math.cos(t) - y * Math.sin(t)) * much).toFixed(3)); f.style.setProperty('--gy', ((x * Math.sin(t) + y * Math.cos(t)) * much).toFixed(3));
  f.classList.add('watch');
}
document.addEventListener('pointermove', e => { look = [e.clientX, e.clientY]; clearTimeout(rest); rest = setTimeout(() => { look = null; watch(); }, 2500); watch(); });
document.documentElement.addEventListener('pointerleave', () => { look = null; watch(); });
let held;
document.addEventListener('dragstart', e => { const b = e.target.closest?.('[data-bot]'); if (!b) return; held = b.dataset.bot; e.dataTransfer.setData('text/plain', held); setTimeout(() => b.classList.add('lifted')); });
document.addEventListener('dragover', e => { const z = e.target.closest?.('[data-drop]'); $('.over')?.classList.remove('over'); if (held && z) { e.preventDefault(); z.classList.add('over'); } });
document.addEventListener('drop', e => { const z = e.target.closest?.('[data-drop]'); if (!held || !z) return; e.preventDefault(); const to = z.dataset.drop, b = bot(held); if (to === 'pin') b.pinned = true; else Object.assign(b, { pinned: false, part: to === 'none' ? null : +to }); });
document.addEventListener('dragend', () => { held = null; draw(); });
$('#theme').addEventListener('click', () => { theme(dark() ? 'light' : 'dark'); draw(); });
const theme = t => { document.documentElement.dataset.theme = t; $('#theme').textContent = t === 'dark' ? 'Light' : 'Dark'; };
if (!document.documentElement.dataset.theme) theme(matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'); else theme(document.documentElement.dataset.theme);
addEventListener('hashchange', () => { const h = location.hash.slice(1); if (h !== s.screen) go(h); });
go(location.hash.slice(1) || 'chat');
}
