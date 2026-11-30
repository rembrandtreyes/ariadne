// Modal dialogs: focus moves in, Tab stays inside, Escape closes, focus returns to where it was.
import { html, useEffect, useLayoutEffect, useRef } from '../lib.js';
import { setState, useStore } from '../store.js';
import { GLOSSARY, GLOSSARY_ORDER } from '../glossary.js';
import { Icon } from './ui.js';

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), textarea, select, [tabindex]:not([tabindex="-1"])';

export function Dialog({ title, onClose, children, wide }) {
  const box = useRef(null);
  const prev = useRef(document.activeElement);
  // Layout effect so Escape and the focus trap work the instant the dialog is on screen.
  useLayoutEffect(() => {
    const el = box.current;
    const first = el && el.querySelector('h2');
    if (first) first.focus();
    const onKey = e => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); onClose(); return; }
      if (e.key !== 'Tab' || !el) return;
      const items = [...el.querySelectorAll(FOCUSABLE)];
      if (!items.length) return;
      const a = items[0], z = items[items.length - 1];
      if (e.shiftKey && (document.activeElement === a || !el.contains(document.activeElement))) { e.preventDefault(); z.focus(); }
      else if (!e.shiftKey && document.activeElement === z) { e.preventDefault(); a.focus(); }
    };
    document.addEventListener('keydown', onKey, true);
    return () => {
      document.removeEventListener('keydown', onKey, true);
      const p = prev.current;
      if (p && p.focus && document.contains(p)) p.focus();
    };
  }, []);
  return html`<div class="overlay" onPointerDown=${e => { if (e.target === e.currentTarget) onClose(); }}>
    <div class="dialog" role="dialog" aria-modal="true" aria-label=${title} ref=${box} style=${wide ? { width: 'min(820px, 100%)' } : null}>
      <div class="dh"><h2 tabindex="-1">${title}</h2><button type="button" class="iconbtn" aria-label="Close" onClick=${onClose}><${Icon} name="close" /></button></div>
      <div class="db">${children}</div>
    </div></div>`;
}

const close = () => setState({ dialog: null });

const KEYS = [
  [['⌘', 'K'], 'Search symbols, files and modules, or run a command (also Ctrl K or /)'],
  [['g', 'o'], 'Go to Overview'], [['g', 'm'], 'Go to Map'], [['g', 'i'], 'Go to Impact'], [['g', 'h'], 'Go to Health'],
  [['t'], 'Switch between Production and With tests'],
  [['?'], 'Show this list'],
  [['Esc'], 'Close the inspector, a popover or a dialog'],
  [['↑', '↓', '↵'], 'Move through and open search results'],
];

function Shortcuts() {
  return html`<${Dialog} title="Keyboard shortcuts" onClose=${close}><dl class="keys">${KEYS.map(([k, d]) => html`<dt>${k.map(x => html`<kbd>${x}</kbd>`)}</dt><dd>${d}</dd>`)}</dl><//>`;
}

function Glossary() {
  return html`<${Dialog} title="Glossary" onClose=${close} wide=${true}><div class="gloss">${GLOSSARY_ORDER.map(id => {
    const t = GLOSSARY[id];
    return html`<section id=${`g-${id}`}><h3>${t.term}</h3><p>${t.what}</p><p class="dim"><b>How:</b> ${t.how}</p><p class="dim"><b>So what:</b> ${t.act}${t.tool ? html` <b>Agent:</b> <code>${t.tool}</code>` : ''}</p></section>`;
  })}</div><//>`;
}

function CopyFallback({ text }) {
  const ta = useRef(null);
  useEffect(() => { if (ta.current) ta.current.select(); }, []);
  return html`<${Dialog} title="Copy this text" onClose=${close}><p class="dim" style=${{ margin: '0 0 10px' }}>Your browser blocked automatic copying. Press ⌘C or Ctrl+C. The text is already selected.</p><textarea ref=${ta} readonly aria-label="Text to copy" value=${text}></textarea><//>`;
}

export function DialogHost() {
  const d = useStore(s => s.dialog);
  if (!d) return null;
  if (d.kind === 'shortcuts') return html`<${Shortcuts} />`;
  if (d.kind === 'glossary') return html`<${Glossary} />`;
  if (d.kind === 'copy') return html`<${CopyFallback} text=${d.text} />`;
  return null;
}
