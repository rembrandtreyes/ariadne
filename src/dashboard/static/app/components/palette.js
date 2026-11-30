// ⌘K palette: one box to jump anywhere or run any command. ARIA combobox + listbox pattern.
import { html, useEffect, useMemo, useRef, useState } from '../lib.js';
import { getJSON, fetchJSON, buildUrl } from '../api.js';
import { getState, setState, setPref, useStore } from '../store.js';
import { navigate, href } from '../router.js';
import { copyText } from '../copy.js';
import { threadMarkdown } from '../thread.js';
import { fmt, plural } from '../format.js';

function fuzzy(q, text) {
  const s = text.toLowerCase();
  const i = s.indexOf(q);
  if (i >= 0) return 200 - i * 2 - (s.length - q.length) * 0.3 + (i === 0 || /[^a-z0-9]/.test(s[i - 1]) ? 40 : 0);
  let p = 0, sc = 0, last = -2;
  for (const ch of q) {
    const j = s.indexOf(ch, p);
    if (j < 0) return -1;
    sc += (j === last + 1 ? 4 : 1) + (j === 0 || /[^a-z0-9]/.test(s[j - 1]) ? 3 : 0);
    last = j; p = j + 1;
  }
  return sc - s.length * 0.1;
}

function Mark({ text, q }) {
  const i = q ? text.toLowerCase().indexOf(q) : -1;
  if (i < 0) return text;
  return html`${text.slice(0, i)}<mark>${text.slice(i, i + q.length)}</mark>${text.slice(i + q.length)}`;
}

function commands() {
  const s = getState();
  return [
    { label: 'Go to Overview', run: href.overview() },
    { label: 'Go to Map', run: href.map() },
    { label: 'Go to Impact: plan a change', run: href.impact() },
    { label: 'Go to Health', run: href.health() },
    { label: s.prefs.scope === 'all' ? 'Scope: Production only' : 'Scope: With tests', run: () => setPref('scope', s.prefs.scope === 'all' ? 'prod' : 'all') },
    { label: s.prefs.explain ? 'Explanations: hide' : 'Explanations: show', run: () => setPref('explain', !s.prefs.explain) },
    { label: 'Theme: follow system', run: () => setPref('theme', 'system') },
    { label: 'Theme: light', run: () => setPref('theme', 'light') },
    { label: 'Theme: dark', run: () => setPref('theme', 'dark') },
    { label: 'Copy thread for an agent', run: () => copyText(threadMarkdown(), 'Thread copied as Markdown') },
    { label: 'Show keyboard shortcuts', run: () => setState({ dialog: { kind: 'shortcuts' } }) },
    { label: 'Open the glossary', run: () => setState({ dialog: { kind: 'glossary' } }) },
  ];
}

export function Palette() {
  const open = useStore(s => s.paletteOpen);
  if (!open) return null;
  return html`<${PaletteBox} />`;
}

function PaletteBox() {
  const [q, setQ] = useState('');
  const [active, setActive] = useState(0);
  const [symbols, setSymbols] = useState({ q: '', items: [], loading: false, error: null });
  const [catalog, setCatalog] = useState({ modules: [], files: [] });
  const input = useRef(null);
  const list = useRef(null);
  const prev = useRef(document.activeElement);
  const close = () => setState({ paletteOpen: false });

  useEffect(() => {
    if (input.current) input.current.focus();
    Promise.allSettled([getJSON('/api/architecture', { scope: 'all' }), getJSON('/api/files', { scope: 'all' })]).then(([a, f]) => {
      setCatalog({ modules: a.status === 'fulfilled' ? a.value.modules || [] : [], files: f.status === 'fulfilled' ? f.value.files || [] : [] });
    });
    return () => { const p = prev.current; if (p && p.focus && document.contains(p)) p.focus(); };
  }, []);

  // Live symbol search, debounced and cancellable.
  useEffect(() => {
    const term = q.trim();
    if (term.length < 2) { setSymbols({ q: term, items: [], loading: false, error: null }); return undefined; }
    const ctl = new AbortController();
    setSymbols(s => ({ ...s, loading: true }));
    const t = setTimeout(() => {
      fetchJSON(buildUrl('/api/search', { q: term, limit: 20 }), { signal: ctl.signal }).then(
        items => setSymbols({ q: term, items: Array.isArray(items) ? items : [], loading: false, error: null }),
        err => { if (err.name !== 'AbortError') setSymbols({ q: term, items: [], loading: false, error: err }); },
      );
    }, 120);
    return () => { clearTimeout(t); ctl.abort(); };
  }, [q]);

  const groups = useMemo(() => {
    const term = q.trim().toLowerCase();
    const out = [];
    if (!term) {
      const knots = getState().thread.slice().reverse().slice(1, 6);
      if (knots.length) out.push(['Recent', knots.map(k => ({ label: k.label, sub: k.facts, run: k.href, chip: 'recent' }))]);
      out.push(['Commands', commands().slice(0, 7).map(c => ({ ...c, chip: 'cmd' }))]);
      return out;
    }
    const rank = (items, key, n) => items.map(x => [fuzzy(term, key(x)), x]).filter(a => a[0] > 0).sort((a, b) => b[0] - a[0]).slice(0, n).map(a => a[1]);
    const cmds = rank(commands(), c => c.label, 4);
    if (cmds.length) out.push(['Commands', cmds.map(c => ({ ...c, chip: 'cmd', q: term }))]);
    const mods = rank(catalog.modules, m => m.name, 4);
    if (mods.length) out.push(['Modules', mods.map(m => ({ label: `${m.name}/`, right: plural(m.symbols, 'symbol'), run: href.module(m.name), chip: 'module', q: term }))]);
    const files = rank(catalog.files, f => f.path, 5);
    if (files.length) out.push(['Files', files.map(f => ({ label: f.path, right: `${fmt(f.commits)} commits`, run: href.file(f.path), chip: 'file', q: term }))]);
    if (symbols.items.length) {
      out.push(['Symbols', symbols.items.map(s => ({
        label: s.qualified_name || s.name, sub: `${s.file}:${s.line_start}`, right: s.callers_prod != null ? plural(s.callers_prod, 'caller') : '',
        run: href.symbol(s.id), chip: s.kind, q: term,
      }))]);
    }
    return out;
  }, [q, symbols, catalog]);

  const flat = groups.flatMap(g => g[1]);
  const act = Math.min(active, Math.max(0, flat.length - 1));
  useEffect(() => {
    const el = list.current && list.current.querySelector(`#pal-opt-${act}`);
    if (el) el.scrollIntoView({ block: 'nearest' });
  }, [act, flat.length]);

  const run = item => {
    if (!item) return;
    close();
    if (typeof item.run === 'function') item.run(); else navigate(item.run);
  };
  const onKey = e => {
    if (e.key === 'ArrowDown') { e.preventDefault(); setActive(Math.min(act + 1, flat.length - 1)); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(Math.max(act - 1, 0)); }
    else if (e.key === 'Home') { e.preventDefault(); setActive(0); }
    else if (e.key === 'End') { e.preventDefault(); setActive(flat.length - 1); }
    else if (e.key === 'Enter') { e.preventDefault(); run(flat[act]); }
    else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); }
  };

  let n = 0;
  const term = q.trim();
  const status = term.length >= 2 && symbols.loading ? 'Searching…'
    : symbols.error ? `Search failed: ${symbols.error.message}`
    : term && !flat.length ? 'No matches. Try part of a name, like "resolve" or "db/query".' : '';
  return html`<div class="overlay" onPointerDown=${e => { if (e.target === e.currentTarget) close(); }}>
    <div class="palbox" role="dialog" aria-modal="true" aria-label="Search and commands">
      <input ref=${input} value=${q} onInput=${e => { setQ(e.currentTarget.value); setActive(0); }} onKeyDown=${onKey}
        role="combobox" aria-expanded="true" aria-controls="pal-list" aria-autocomplete="list"
        aria-activedescendant=${flat.length ? `pal-opt-${act}` : null}
        placeholder="Jump to a symbol, file or module, or type a command" autocomplete="off" spellcheck="false" aria-label="Search" />
      <div class="pr" id="pal-list" role="listbox" aria-label="Results" ref=${list}>
        ${groups.map(([h, items]) => html`<div role="group" aria-label=${h}><div class="gh" aria-hidden="true">${h}</div>${items.map(it => {
          const i = n++;
          return html`<div class="pi" role="option" id=${`pal-opt-${i}`} aria-selected=${i === act} onPointerMove=${() => setActive(i)} onClick=${() => run(it)}>
            <span class="kind">${it.chip === 'cmd' ? '›' : it.chip}</span>
            <span class="nm"><${Mark} text=${it.label} q=${it.q} />${it.sub && html`<small>${it.sub}</small>`}</span>
            <span class="r">${it.right || ''}</span></div>`;
        })}</div>`)}
        ${status && html`<div class="state" role="status" style=${{ padding: '18px' }}>${status}</div>`}
      </div>
      <div class="pf"><span><kbd>↑</kbd> <kbd>↓</kbd> move</span><span><kbd>↵</kbd> open</span><span><kbd>esc</kbd> close</span><span><kbd>?</kbd> all shortcuts</span></div>
    </div></div>`;
}
