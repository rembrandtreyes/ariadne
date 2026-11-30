// Shared building blocks. Every metric label can explain itself (Term), every card can say where its
// numbers come from (DataSource), and every chart has a table alternative (ViewToggle).
import { html, useState, useRef, useLayoutEffect, useId, useDismiss, placePopover } from '../lib.js';
import { GLOSSARY } from '../glossary.js';
import { useStore, getState } from '../store.js';
import { splitPath, relTime } from '../format.js';
import { copyText } from '../copy.js';

const P = {
  overview: 'M4 20v-7h4v7zM10 20V4h4v16zM16 20V9h4v11z',
  map: 'M3 3.5h7v5H3zM14 3.5h7v5h-7zM8.5 15.5h7v5h-7zM6.5 8.5c0 4 5.5 3 5.5 7M17.5 8.5c0 4-5.5 3-5.5 7',
  impact: 'M12 10a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM12 6.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM12 2.5a9.5 9.5 0 1 0 0 19 9.5 9.5 0 0 0 0-19z',
  health: 'M3 12.5h4l2.2-6 4.6 11 2.2-5h5',
  search: 'M11 4.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM20 20l-4.2-4.2',
  help: 'M12 2.5a9.5 9.5 0 1 0 0 19 9.5 9.5 0 0 0 0-19zM9.5 9.3a2.6 2.6 0 0 1 5 .9c0 1.7-2.5 2.2-2.5 3.8M12 17.2v.1',
  close: 'M6 6l12 12M18 6L6 18',
  copy: 'M9 9h10v11H9zM5 15V4h10',
  editor: 'M14 4h6v6M20 4l-9 9M18 14v5H5V6h5',
  info: 'M12 2.5a9.5 9.5 0 1 0 0 19 9.5 9.5 0 0 0 0-19zM12 11v6M12 7.5v.1',
  arrow: 'M5 12h14M13 6l6 6-6 6',
  compass: 'M12 2.5a9.5 9.5 0 1 0 0 19 9.5 9.5 0 0 0 0-19zM15.5 8.5l-2 5-5 2 2-5z',
  wrench: 'M14.5 6.5a4 4 0 0 0 5 5L12 19a2.1 2.1 0 0 1-3-3l7.5-7.5zM5 5l3 3',
  pulse: 'M3 12.5h4l2.2-6 4.6 11 2.2-5h5',
  thread: 'M4 18c4 0 4-12 8-12s4 12 8 12',
  check: 'M5 12.5l4.5 4.5L19 7.5',
  layers: 'M12 3l9 5-9 5-9-5zM3 13l9 5 9-5',
};
export const Icon = ({ name, cls = '', label }) => html`<svg class=${`ico ${cls}`} viewBox="0 0 24 24" aria-hidden=${label ? null : 'true'} role=${label ? 'img' : null} aria-label=${label || null}><path d=${P[name] || ''} /></svg>`;

export const Mark = () => html`<svg width="28" height="28" viewBox="0 0 28 28" aria-hidden="true"><rect x="2.5" y="2.5" width="23" height="23" rx="5" fill="none" stroke="currentColor" stroke-width="1.7" stroke-dasharray="76 8" stroke-dashoffset="-4"/><rect x="8" y="8" width="12" height="12" rx="3" fill="none" stroke="currentColor" stroke-width="1.7" stroke-dasharray="38 7" stroke-dashoffset="-27"/><path d="M14 .5v5h-3.5v6H14" fill="none" stroke="var(--thread)" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/><circle cx="14" cy="14" r="2.2" fill="var(--thread)"/></svg>`;

/** A popover anchored to a trigger button. */
function Popover({ open, onClose, anchor, label, children, align }) {
  const pop = useRef(null);
  useDismiss(open, refocus => { onClose(); if (refocus && anchor.current) anchor.current.focus(); }, [pop, anchor]);
  useLayoutEffect(() => { if (open) placePopover(anchor.current, pop.current, { align }); }, [open]);
  if (!open) return null;
  return html`<div class="pop" role="dialog" aria-label=${label} ref=${pop}>${children}</div>`;
}

function TermBody({ t }) {
  const explain = useStore(s => s.prefs.explain);
  return html`
    <h3>${t.term}</h3>
    <p>${t.what}</p>
    <dl>
      <dt>How</dt><dd>${t.how}</dd>
      <dt>So what</dt><dd>${t.act}</dd>
      ${t.tool && html`<dt>Agent</dt><dd><code>${t.tool}</code> <span class="dim">MCP tool</span></dd>`}
    </dl>
    ${!explain && html`<p class="dim">Tip: turn on explanations in Settings to see guidance on every screen.</p>`}`;
}

/** A label that explains itself: dotted underline, click or Enter for the definition. */
export function Term({ id, children }) {
  const t = GLOSSARY[id];
  const [open, setOpen] = useState(false);
  const btn = useRef(null);
  if (!t) return children;
  return html`<span class="term"><button type="button" class="term-btn" ref=${btn} aria-expanded=${open} aria-haspopup="dialog" onClick=${() => setOpen(o => !o)}>${children || t.term}</button><${Popover} open=${open} onClose=${() => setOpen(false)} anchor=${btn} label=${t.term}><${TermBody} t=${t} /><//></span>`;
}

/** A small "?" button for places where the label itself is a control (table headers). */
export function Hint({ id }) {
  const t = GLOSSARY[id];
  const [open, setOpen] = useState(false);
  const btn = useRef(null);
  if (!t) return null;
  return html`<button type="button" class="qbtn" ref=${btn} aria-label=${`What is ${t.term}?`} aria-expanded=${open} onClick=${e => { e.stopPropagation(); setOpen(o => !o); }}>?</button><${Popover} open=${open} onClose=${() => setOpen(false)} anchor=${btn} label=${t.term}><${TermBody} t=${t} /><//>`;
}

/** Guidance text that principals can switch off in Settings. */
export function Explain({ children, block }) {
  const on = useStore(s => s.prefs.explain);
  return on ? html`<p class=${`explain${block ? ' block' : ''}`}>${children}</p>` : null;
}

/** Where a card's numbers come from: endpoint (as curl), the agent's MCP tool, the formula, freshness. */
export function DataSource({ endpoint, tool, formula, note }) {
  const [open, setOpen] = useState(false);
  const btn = useRef(null);
  const indexed = useStore(s => s.health && s.health.last_indexed);
  const curl = `curl -s 'http://${location.host}${endpoint}'`;
  return html`<button type="button" class="iconbtn" ref=${btn} aria-label="About this data" title="About this data" aria-expanded=${open} onClick=${() => setOpen(o => !o)}><${Icon} name="info" cls="sm" /></button>
    <${Popover} open=${open} onClose=${() => setOpen(false)} anchor=${btn} label="About this data" align="end">
      <h3>About this data</h3>
      <dl>
        <dt>API</dt><dd><code>GET ${endpoint}</code></dd>
        ${tool && html`<dt>Agent</dt><dd><code>${tool}</code> <span class="dim">MCP tool, same data</span></dd>`}
        ${formula && html`<dt>Formula</dt><dd>${formula}</dd>`}
        ${note && html`<dt>Note</dt><dd>${note}</dd>`}
        <dt>Indexed</dt><dd>${indexed ? `${relTime(indexed)} (${new Date(indexed).toLocaleString()})` : 'unknown'}</dd>
      </dl>
      <div class="row"><button type="button" class="btn sm" onClick=${() => copyText(curl, 'curl command copied')}><${Icon} name="copy" cls="sm" />Copy as curl</button></div>
    <//>`;
}

/** Chart / Table switch, so every picture has an exact, accessible alternative. */
export function ViewToggle({ value, onChange, label = 'Show as' }) {
  return html`<div class="viewtog" role="group" aria-label=${label}>
    <button type="button" aria-pressed=${value === 'chart'} onClick=${() => onChange('chart')}>Chart</button>
    <button type="button" aria-pressed=${value === 'table'} onClick=${() => onChange('table')}>Table</button>
  </div>`;
}

export function PathText({ path, title }) {
  const { dir, base } = splitPath(path || '');
  return html`<span class="path" title=${title || path}><i>${dir}</i>${base}</span>`;
}

export function editorUrl(absPath, line) {
  const editor = getState().prefs.editor;
  if (!absPath || editor === 'none') return null;
  const p = absPath.replace(/\\/g, '/');
  const l = line || 1;
  switch (editor) {
    case 'cursor': return `cursor://file/${encodeURI(p)}:${l}`;
    case 'idea': return `idea://open?file=${encodeURIComponent(absPath)}&line=${l}`;
    case 'zed': return `zed://file/${encodeURI(p)}:${l}`;
    default: return `vscode://file/${encodeURI(p)}:${l}`;
  }
}

export function EditorLink({ abs, line, children, cls = 'btn' }) {
  useStore(s => s.prefs.editor);
  const url = editorUrl(abs, line);
  if (!url) return null;
  return html`<a class=${cls} href=${url} title="Open in your editor (change the editor in Settings)">${children || html`<${Icon} name="editor" cls="sm" />Open in editor`}</a>`;
}

export function Bar({ value, max, tone = '' }) {
  const w = max > 0 ? Math.max(0, Math.min(100, (value / max) * 100)) : 0;
  return html`<span class=${`bar ${tone}`} aria-hidden="true"><i style=${{ width: `${w.toFixed(1)}%` }}></i></span>`;
}

export function Loading({ lines = 3, box = true }) {
  return html`<div aria-busy="true" aria-live="polite"><span class="sr">Loading</span><span class="skel h1"></span>${Array.from({ length: lines }, () => html`<span class="skel l"></span>`)}${box && html`<span class="skel box"></span>`}</div>`;
}

export function ErrorState({ error, onRetry, title = 'This view could not load' }) {
  const hint = !error ? null
    : error.code === 'offline' ? 'Start it again with `ariadne dash`, then retry.'
    : error.code === 'timeout' ? 'Large indexes can be slow the first time. Retry, or narrow the view.'
    : error.status === 404 ? 'It may have been removed or renamed since the last index. Search for it with ⌘K.'
    : error.status === 409 ? 'More than one symbol matches that name. Pick one from search.'
    : error.status >= 500 ? 'The server hit an error. Check the terminal running `ariadne dash` for details.'
    : null;
  return html`<div class="state err" role="alert"><h2>${title}</h2><p>${error ? error.message : 'Unknown error.'}</p>${hint && html`<p class="dim">${hint}</p>`}${onRetry && html`<div class="actions"><button type="button" class="btn" onClick=${onRetry}>Retry</button></div>`}</div>`;
}

export function Empty({ title, children }) {
  return html`<div class="state"><h2>${title}</h2>${children && html`<p>${children}</p>`}</div>`;
}

/** Card header with title, optional term, and right-side tools. */
export function CardHead({ title, side, children }) {
  return html`<div class="ch"><h2>${title}</h2><div class="side">${side}${children}</div></div>`;
}
