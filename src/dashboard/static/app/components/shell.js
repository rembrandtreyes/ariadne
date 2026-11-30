// The application frame: rail, top bar, main view, inspector, thread bar, plus global overlays.
import { html, useEffect, useRef, useState, useLayoutEffect, useDismiss, placePopover } from '../lib.js';
import { useStore, setState, setPref, getState } from '../store.js';
import { useRoute, href, navigate, withSel } from '../router.js';
import { visit, useThread, threadMarkdown, clearThread } from '../thread.js';
import { copyText } from '../copy.js';
import { relTime, fmt } from '../format.js';
import { Icon, Mark, Term } from './ui.js';
import { Palette } from './palette.js';
import { DialogHost } from './dialogs.js';
import { Inspector } from './inspector.js';
import { Overview } from '../views/overview.js';
import { MapView } from '../views/map.js';
import { SymbolView } from '../views/symbol.js';
import { ImpactView } from '../views/impact.js';
import { HealthView } from '../views/health.js';

const NAV = [
  ['overview', 'Overview', href.overview()],
  ['map', 'Map', href.map()],
  ['impact', 'Impact', href.impact()],
  ['health', 'Health', href.health()],
];

function Rail({ view }) {
  return html`<nav class="rail" aria-label="Main">
    <a class="mark" href=${href.overview()} aria-label="Ariadne home"><${Mark} /></a>
    ${NAV.map(([v, label, to]) => html`<a class="nav" href=${to} aria-current=${view === v ? 'page' : null} aria-label=${label}><${Icon} name=${v} /><span class="tip-label" aria-hidden="true">${label}</span></a>`)}
    <button type="button" class="nav only-narrow" aria-label="Search" onClick=${() => setState({ paletteOpen: true })}><${Icon} name="search" /></button>
    <div class="rail-spacer"></div>
  </nav>`;
}

function Crumbs({ route }) {
  const thread = useThread();
  const here = thread.find(k => k.href === route.raw);
  const parts = [[href.overview(), 'ariadne']];
  const v = route.view;
  if (v === 'map') parts.push([href.map(), 'Map']);
  if (v === 'health') parts.push([href.health(), 'Health']);
  if (v === 'impact') parts.push([href.impact(), 'Impact']);
  if (v === 'symbol') parts.push([null, here ? here.label : 'Symbol']);
  if (v === 'impact' && route.segs[1]) parts.push([null, here ? here.label.replace(/^plan · /, '') : route.segs[1]]);
  if (route.sel) parts.push([null, route.sel.kind === 'module' ? `${route.sel.id}/` : route.sel.id]);
  return html`<nav class="crumbs" aria-label="Breadcrumb">${parts.map(([to, label], i) => {
    const last = i === parts.length - 1;
    return html`${i > 0 && html`<span class="sep" aria-hidden="true">/</span>`}${last ? html`<span aria-current="page" class=${i ? 'mono' : ''}>${label}</span>` : html`<a href=${to}>${label}</a>`}`;
  })}</nav>`;
}

function Status() {
  const health = useStore(s => s.health);
  const online = useStore(s => s.online);
  useStore(s => s.clock);
  if (!online) return html`<span class="status off" role="status" title="The dashboard server is not answering. Start it again with: ariadne dash"><i></i><span class="txt">Disconnected</span></span>`;
  const when = health && relTime(health.last_indexed);
  return html`<span class="status" title=${health && health.last_indexed ? `Last indexed ${new Date(health.last_indexed).toLocaleString()}` : 'Index time unknown'}><i></i><span class="txt">${when ? `Indexed ${when}` : 'Index ready'}</span></span>`;
}

function Settings() {
  const [open, setOpen] = useState(false);
  const btn = useRef(null);
  const pop = useRef(null);
  const prefs = useStore(s => s.prefs);
  useDismiss(open, refocus => { setOpen(false); if (refocus && btn.current) btn.current.focus(); }, [btn, pop]);
  useLayoutEffect(() => { if (open) { placePopover(btn.current, pop.current, { align: 'end' }); const f = pop.current && pop.current.querySelector('input'); if (f) f.focus(); } }, [open]);
  const radio = (name, value, label) => html`<label><input type="radio" name=${name} checked=${prefs[name] === value} onChange=${() => setPref(name, value)} />${label}</label>`;
  const act = fn => () => { setOpen(false); fn(); };
  return html`<button type="button" class="iconbtn" ref=${btn} aria-label="Help and settings" title="Help and settings" aria-haspopup="dialog" aria-expanded=${open} onClick=${() => setOpen(o => !o)}><${Icon} name="help" /></button>
    ${open && html`<div class="menu" role="dialog" aria-label="Help and settings" ref=${pop}>
      <fieldset><legend>Guidance</legend><label><input type="checkbox" checked=${prefs.explain} onChange=${e => setPref('explain', e.currentTarget.checked)} />Show explanations and next steps</label></fieldset>
      <fieldset><legend>Theme</legend>${radio('theme', 'system', 'Follow system')}${radio('theme', 'light', 'Light')}${radio('theme', 'dark', 'Dark')}</fieldset>
      <fieldset><legend>Open files in</legend>${radio('editor', 'vscode', 'VS Code')}${radio('editor', 'cursor', 'Cursor')}${radio('editor', 'idea', 'JetBrains IDEs')}${radio('editor', 'zed', 'Zed')}${radio('editor', 'none', 'Don’t link to an editor')}</fieldset>
      <button type="button" class="mi" onClick=${act(() => setState({ dialog: { kind: 'shortcuts' } }))}>Keyboard shortcuts <kbd>?</kbd></button>
      <button type="button" class="mi" onClick=${act(() => setState({ dialog: { kind: 'glossary' } }))}>Glossary of terms</button>
      <button type="button" class="mi" onClick=${act(() => { setPref('startDismissed', false); navigate(href.overview()); })}>Show the “Start here” guide</button>
    </div>`}`;
}

function TopBar({ route }) {
  const scope = useStore(s => s.prefs.scope);
  return html`<header class="top">
    <${Crumbs} route=${route} />
    <button type="button" class="find" onClick=${() => setState({ paletteOpen: true })} aria-label="Search symbols, files and modules (Command K)"><${Icon} name="search" cls="sm" /><span>Search symbols, files, modules</span><kbd>⌘K</kbd></button>
    <div class="seg" role="group" aria-label="Which code to count">
      <button type="button" aria-pressed=${scope === 'prod'} onClick=${() => setPref('scope', 'prod')} title="Count only code you ship (t)">Production</button>
      <button type="button" aria-pressed=${scope === 'all'} onClick=${() => setPref('scope', 'all')} title="Also count test code (t)">With tests</button>
    </div>
    <${Settings} />
    <${Status} />
  </header>`;
}

function ThreadBar({ route }) {
  const knots = useThread();
  const list = useRef(null);
  useEffect(() => { if (list.current) list.current.scrollLeft = list.current.scrollWidth; }, [knots.length]);
  return html`<footer class="foot" aria-label="Your thread">
    <span class="lbl"><${Icon} name="thread" cls="sm" /><${Term} id="thread">Thread</${Term}></span>
    <ol class="knots" ref=${list}>${knots.map(k => html`<li><a class="knot" href=${k.href} aria-current=${k.href === route.raw ? 'true' : null} title=${k.facts || k.label}>${k.label}</a></li>`)}</ol>
    ${knots.length > 1 && html`<button type="button" class="btn sm" onClick=${clearThread} title="Start a new thread">Clear</button>`}
    <button type="button" class="btn sm" onClick=${() => copyText(threadMarkdown(getState().repoName), 'Thread copied as Markdown')} title="Copy everything you looked at, with key numbers, as Markdown for an AI agent"><${Icon} name="copy" cls="sm" />Copy for agent</button>
  </footer>`;
}

function Toasts() {
  const toasts = useStore(s => s.toasts);
  return html`<div class="toasts" role="status" aria-live="polite">${toasts.map(t => html`<div class="toast">${t.message}</div>`)}</div>`;
}

function NotFound() {
  return html`<div class="page"><div class="state"><h1 class="page-h" style=${{ margin: '0 auto 8px' }}>There is nothing at this address</h1><p>The link may be from an older version of the dashboard.</p><div class="actions"><a class="btn pri" href=${href.overview()}>Go to Overview</a><button type="button" class="btn" onClick=${() => setState({ paletteOpen: true })}>Search</button></div></div></div>`;
}

const VIEWS = { overview: Overview, map: MapView, symbol: SymbolView, impact: ImpactView, health: HealthView, notfound: NotFound };

export function App() {
  const route = useRoute();
  const main = useRef(null);
  const first = useRef(true);
  const lastPath = useRef(route.raw.split('?')[0]);
  useEffect(() => {
    visit(route);
    const path = route.raw.split('?')[0];
    // Move focus to the new page's heading for keyboard and screen-reader users (not on first load,
    // and not when only the inspector selection changed).
    if (!first.current && path !== lastPath.current) {
      if (main.current) main.current.scrollTop = 0;
      requestAnimationFrame(() => { const h = main.current && main.current.querySelector('h1'); if (h) { h.setAttribute('tabindex', '-1'); h.focus({ preventScroll: true }); } });
    }
    first.current = false;
    lastPath.current = path;
  }, [route.raw]);
  const View = VIEWS[route.view] || NotFound;
  const showInsp = !!route.sel && ['overview', 'map', 'health'].includes(route.view);
  return html`<a class="skip" href="#main" onClick=${e => { e.preventDefault(); if (main.current) main.current.focus(); }}>Skip to content</a>
    <div class="app">
      <${Rail} view=${route.view} />
      <${TopBar} route=${route} />
      <main id="main" ref=${main} tabindex="-1"><${View} route=${route} key=${route.view === 'symbol' || route.view === 'impact' ? route.raw.split('?')[0] : route.view} /></main>
      ${showInsp && html`<${Inspector} route=${route} key=${`${route.sel.kind}:${route.sel.id}`} />`}
      <${ThreadBar} route=${route} />
    </div>
    <${Palette} /><${DialogHost} /><${Toasts} />`;
}
