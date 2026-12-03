// ⌘K: one box to jump anywhere. Functions trace, files and modules open on the map.
// Implements the ARIA combobox + listbox pattern: focus stays in the input, arrows move the active option.
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { searchSymbols, type SearchHit } from '../api';
import { go } from '../lib/app-state';
import type { Model } from '../lib/model';
import { Icon } from './icons';

type Opt = { key: string; kind: 'fn' | 'file' | 'module'; label: string; sub: string; hint?: string; run: () => void };

export function Palette({ open, onClose, model }: { open: boolean; onClose: () => void; model: Model | null }) {
  const [q, setQ] = useState('');
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const listId = useId();

  useLayoutEffect(() => { if (open) { setQ(''); setHits([]); setActive(0); input.current?.focus(); } }, [open]);
  useEffect(() => {
    const term = q.trim();
    if (!open || term.length < 2) { setHits([]); return; }
    const ctl = new AbortController();
    const t = setTimeout(() => { searchSymbols(term, ctl.signal).then(setHits).catch(() => { /* aborted or offline: keep local results */ }); }, 110);
    return () => { clearTimeout(t); ctl.abort(); };
  }, [q, open]);

  const opts = useMemo<Opt[]>(() => {
    if (!model) return [];
    const term = q.trim().toLowerCase();
    const close = (f: () => void) => () => { onClose(); f(); };
    const fnOpt = (id: string, name: string, file: string, line: number, hint?: string): Opt =>
      ({ key: `s${id}`, kind: 'fn', label: name, sub: `${file}:${line}`, hint, run: close(() => go.trace(id)) });
    if (!term) {
      const top = [...model.ix.callers].map(([id, cs]) => ({ id, n: cs.size, s: model.ix.syms.get(id) }))
        .filter(x => x.s && x.s.scope === 'prod' && !['new', 'default'].includes(x.s.name)).sort((a, b) => b.n - a.n).slice(0, 6);
      return [
        ...top.map(x => fnOpt(x.id, x.s!.qn, x.s!.file, x.s!.line, `${x.n} callers`)),
        ...model.arch.modules.slice().sort((a, b) => b.symbols - a.symbols).slice(0, 5)
          .map(m => ({ key: `m${m.name}`, kind: 'module' as const, label: `${m.name}/`, sub: `${m.files} files · ${m.lines.toLocaleString()} lines`, run: close(() => go.map({ module: m.name })) })),
      ];
    }
    const mods = model.arch.modules.filter(m => m.name.toLowerCase().includes(term)).slice(0, 3)
      .map(m => ({ key: `m${m.name}`, kind: 'module' as const, label: `${m.name}/`, sub: `${m.files} files · ${m.lines.toLocaleString()} lines`, run: close(() => go.map({ module: m.name })) }));
    const files = model.allFiles.filter(f => f.path.toLowerCase().includes(term)).slice(0, 4)
      .map(f => ({ key: `f${f.path}`, kind: 'file' as const, label: f.path, sub: `${f.module}/ · ${f.lines.toLocaleString()} lines${f.scope === 'test' ? ' · test' : ''}`, run: close(() => go.map({ file: f.path })) }));
    // Functions open in Impact; types and other symbols that aren't in the call graph open their file instead.
    const fns = hits.map(h => (model.ix.syms.has(h.id)
      ? fnOpt(h.id, h.qualified_name || h.name, h.file, h.line_start, h.kind)
      : { key: `s${h.id}`, kind: 'fn' as const, label: h.qualified_name || h.name, sub: `${h.kind} · ${h.file}:${h.line_start}`, hint: 'Map', run: close(() => go.map({ file: h.file })) }));
    return [...fns, ...files, ...mods];
  }, [model, q, hits, onClose]);

  useEffect(() => { setActive(a => Math.min(a, Math.max(0, opts.length - 1))); }, [opts.length]);
  useEffect(() => { document.getElementById(`${listId}-${active}`)?.scrollIntoView({ block: 'nearest' }); }, [active, listId]);
  if (!open) return null;

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); setActive(a => (a + 1) % Math.max(1, opts.length)); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(a => (a - 1 + opts.length) % Math.max(1, opts.length)); }
    else if (e.key === 'Enter') { e.preventDefault(); opts[active]?.run(); }
    else if (e.key === 'Escape') { e.preventDefault(); onClose(); }
  };
  const groups: [Opt['kind'], string][] = [['fn', q.trim() ? 'Functions' : 'Most called'], ['file', 'Files'], ['module', 'Modules']];
  return (
    <div className="scrim" onMouseDown={e => { if (e.target === e.currentTarget) onClose(); }}>
      <div className="pal" role="dialog" aria-modal="true" aria-label="Search the codebase">
        <div className="field">
          <Icon name="search" size={18} />
          <input
            ref={input} value={q} onChange={e => { setQ(e.target.value); setActive(0); }} onKeyDown={onKey}
            placeholder="Search functions, files and modules" aria-label="Search functions, files and modules"
            role="combobox" aria-expanded="true" aria-controls={listId} aria-autocomplete="list"
            aria-activedescendant={opts.length ? `${listId}-${active}` : undefined} spellCheck={false} autoComplete="off"
          />
        </div>
        <div className="pal-list" id={listId} role="listbox" aria-label="Results">
          {!model && <div className="empty">Loading the index…</div>}
          {model && !opts.length && <div className="empty">{q.trim().length < 2 ? 'Keep typing…' : `Nothing matches “${q.trim()}”.`}</div>}
          {groups.map(([kind, label]) => {
            const g = opts.filter(o => o.kind === kind);
            if (!g.length) return null;
            return (
              <div key={kind} role="group" aria-label={label}>
                <div className="pal-group" aria-hidden="true">{label}</div>
                {g.map(o => {
                  const idx = opts.indexOf(o);
                  return (
                    <div key={o.key} id={`${listId}-${idx}`} role="option" aria-selected={idx === active} className="opt"
                      onMouseMove={() => setActive(idx)} onClick={o.run}>
                      <Icon name={o.kind === 'fn' ? 'fn' : o.kind === 'file' ? 'file' : 'module'} />
                      <span><span className="nm">{o.label}</span><span className="sub">{o.sub}</span></span>
                      <span className="k">{o.hint ?? (o.kind === 'fn' ? 'Impact' : 'Map')}</span>
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
        <div className="pal-foot" aria-hidden="true">
          <span><kbd>↑</kbd><kbd>↓</kbd> move</span><span><kbd>↵</kbd> open</span><span><kbd>esc</kbd> close</span>
        </div>
      </div>
    </div>
  );
}
