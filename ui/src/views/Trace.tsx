// Trace: "I'm about to change this function. What breaks, and what do I test?"
// One picture: callers fan out to the left by step (what a change reaches), callees to the right (what it
// relies on). Hover any function to light its thread back to the one you're changing; click to re-centre.
import { useMemo, useRef, useState } from 'react';
import { AnimatePresence, motion } from 'motion/react';
import { usePlan, useSource, useSymbol } from '../api';
import { Icon } from '../components/icons';
import { go } from '../lib/app-state';
import { impactOf, shortName, type GraphIndex, type Impact, type Sym } from '../lib/graph';
import { highlight, langOf } from '../lib/highlight';
import type { Model } from '../lib/model';
import { useSize } from '../lib/use-size';

const NODE_H = 34, STEP = 42, FOCUS_H = 64, HEAD = 74, CAP = 9;
const IGNORE = new Set(['new', 'default']);

export default function TraceView({ model, id, onSearch }: { model: Model; id: string | null; onSearch: () => void }) {
  if (!id) return <Landing model={model} onSearch={onSearch} />;
  const sym = model.ix.syms.get(id);
  if (!sym) {
    return (
      <div className="state" role="status">
        <div>
          <h1>That function isn’t in the call graph</h1>
          <p>It may be a fixture, or the index changed since this link was made.</p>
          <div className="actions" style={{ justifyContent: 'center' }}><button className="btn" onClick={onSearch}><Icon name="search" />Search for a function</button></div>
        </div>
      </div>
    );
  }
  return <Traced model={model} sym={sym} />;
}

function Traced({ model, sym }: { model: Model; sym: Sym }) {
  const impact = useMemo(() => impactOf(model.ix, sym.id, 3, 2), [model.ix, sym.id]);
  const canvas = useRef<HTMLDivElement>(null);
  const size = useSize(canvas);
  return (
    <div className="stage">
      <div className="canvas" ref={canvas} aria-label={`Call flow around ${sym.qn}`} role="region">
        {size.w > 0 && (size.w < 760
          ? <TraceList model={model} sym={sym} impact={impact} />
          : <TraceFlow model={model} sym={sym} impact={impact} w={size.w} h={size.h} />)}
      </div>
      <aside className="rail" aria-label="Change details"><Rail model={model} sym={sym} impact={impact} /></aside>
    </div>
  );
}

type Col = { key: string; side: 'up' | 'focus' | 'down'; depth: number; ids: string[]; tests: string[] };
type Placed = { id: string; kind: 'fn' | 'focus' | 'more' | 'tests'; col: Col; x: number; y: number; w: number; h: number; label: string };

function columnsOf(impact: Impact, focus: string): Col[] {
  const up = impact.up.map((h, i) => ({ key: `u${i + 1}`, side: 'up' as const, depth: i + 1, ids: h.prod, tests: h.tests })).reverse();
  const down = impact.down.map((h, i) => ({ key: `d${i + 1}`, side: 'down' as const, depth: i + 1, ids: h.prod, tests: [] }))
    .filter(c => c.ids.length);
  return [...up, { key: 'f', side: 'focus', depth: 0, ids: [focus], tests: [] }, ...down];
}

function importance(ix: GraphIndex, id: string, side: Col['side']) {
  return side === 'down' ? (ix.callees.get(id)?.size ?? 0) : (ix.callers.get(id)?.size ?? 0);
}

function layout(model: Model, sym: Sym, impact: Impact, w: number, h: number, open: Set<string>) {
  const cols = columnsOf(impact, sym.id);
  const n = cols.length;
  const pad = 28;
  const colW = Math.max(150, Math.min(232, (w - pad * 2 - (n - 1) * 44) / (n + 0.3)));
  const focusW = Math.min(300, colW * 1.3);
  const widths = cols.map(c => (c.side === 'focus' ? focusW : colW));
  const sumW = widths.reduce((a, b) => a + b, 0);
  const gap = n > 1 ? Math.max(36, Math.min(150, (w - pad * 2 - sumW) / (n - 1))) : 0;
  let x = Math.max(pad, (w - sumW - gap * (n - 1)) / 2);
  const xs = widths.map(wd => { const at = x; x += wd + gap; return at; });

  // Order each column by where its parent sits in the column nearer the focus, so wires don't cross.
  const pos = new Map<string, number>([[sym.id, 0]]);
  const placedCols: { col: Col; items: { id: string; kind: Placed['kind']; label: string }[] }[] = cols.map(c => ({ col: c, items: [] }));
  const fi = cols.findIndex(c => c.side === 'focus');
  const order = [fi, ...Array.from({ length: n }, (_, i) => i).filter(i => i !== fi).sort((a, b) => Math.abs(a - fi) - Math.abs(b - fi))];
  for (const ci of order) {
    const c = cols[ci]!, pc = placedCols[ci]!;
    if (c.side === 'focus') { pc.items.push({ id: sym.id, kind: 'focus', label: sym.qn }); continue; }
    const sorted = [...c.ids].sort((a, b) => {
      const pa = pos.get(impact.parent.get(a) ?? '') ?? 1e9, pb = pos.get(impact.parent.get(b) ?? '') ?? 1e9;
      return pa - pb || importance(model.ix, b, c.side) - importance(model.ix, a, c.side);
    });
    const shown = open.has(c.key) ? sorted : sorted.slice(0, CAP);
    // Bare names read best; qualify them only when they'd be ambiguous in this column or too generic alone.
    const names = new Map<string, number>();
    for (const id of shown) { const nm = model.ix.syms.get(id)!.name; names.set(nm, (names.get(nm) ?? 0) + 1); }
    shown.forEach((id, i) => {
      const s = model.ix.syms.get(id)!;
      pos.set(id, i);
      pc.items.push({ id, kind: 'fn', label: (names.get(s.name) ?? 0) > 1 || s.name.length <= 6 ? shortName(s) : s.name });
    });
    if (sorted.length > shown.length) pc.items.push({ id: `more:${c.key}`, kind: 'more', label: `${sorted.length - shown.length} more` });
    else if (open.has(c.key) && sorted.length > CAP) pc.items.push({ id: `more:${c.key}`, kind: 'more', label: 'Show fewer' });
    if (c.tests.length) pc.items.push({ id: `tests:${c.key}`, kind: 'tests', label: `${c.tests.length} test${c.tests.length === 1 ? '' : 's'}` });
  }
  const mid = Math.max(HEAD + 140, h / 2);
  const placed: Placed[] = [];
  let bottom = 0;
  placedCols.forEach((pc, ci) => {
    const hs = pc.items.map(it => (it.kind === 'focus' ? FOCUS_H : NODE_H));
    const total = hs.reduce((a, b) => a + b, 0) + (hs.length - 1) * (STEP - NODE_H);
    let y = Math.max(HEAD, mid - total / 2);
    pc.items.forEach((it, i) => {
      placed.push({ ...it, col: pc.col, x: xs[ci]!, y, w: widths[ci]!, h: hs[i]! });
      y += hs[i]! + (STEP - NODE_H);
    });
    bottom = Math.max(bottom, y);
  });
  const top = Math.min(...placed.map(p => p.y));
  return { cols, xs, widths, placed, headY: Math.max(14, top - 58), height: Math.max(h, bottom + 40) };
}

function wire(a: Placed, b: Placed): string {
  // a is left of b; horizontal S-curve from a's right edge to b's left edge.
  const x1 = a.x + a.w, y1 = a.y + a.h / 2, x2 = b.x, y2 = b.y + b.h / 2, dx = Math.max(24, (x2 - x1) / 2);
  return `M${x1},${y1} C${x1 + dx},${y1} ${x2 - dx},${y2} ${x2},${y2}`;
}

function colTitle(c: Col, alone = false): [string, string] {
  const n = `${c.ids.length} function${c.ids.length === 1 ? '' : 's'}${c.tests.length ? ` · ${c.tests.length} test${c.tests.length === 1 ? '' : 's'}` : ''}`;
  if (c.side === 'focus') return ['You’re changing', alone ? 'calls nothing else in this repo' : ''];
  if (c.side === 'up') return [c.depth === 1 ? 'Calls it directly' : `${c.depth} steps away`, n];
  return [c.depth === 1 ? 'It calls' : '…which call', n];
}

function TraceFlow({ model, sym, impact, w, h }: { model: Model; sym: Sym; impact: Impact; w: number; h: number }) {
  const [open, setOpen] = useState<Set<string>>(new Set());
  const [hover, setHover] = useState<string | null>(null);
  const L = useMemo(() => layout(model, sym, impact, w, h, open), [model, sym, impact, w, h, open]);
  const byId = new Map(L.placed.map(p => [p.id, p]));

  const thread = useMemo(() => {
    const s = new Set<string>();
    for (let c = hover; c; c = impact.parent.get(c) ?? null) { s.add(c); if (c === sym.id) break; }
    return s;
  }, [hover, impact, sym.id]);
  const lit = hover !== null && hover !== sym.id;

  const wires: { key: string; d: string; up: boolean; lit: boolean }[] = [];
  for (const p of L.placed) {
    if (p.kind !== 'fn' && p.kind !== 'tests') continue;
    const parentId = p.kind === 'tests' ? null : impact.parent.get(p.id);
    let par = parentId ? byId.get(parentId) : undefined;
    if (!par && p.kind === 'fn') {
      // Parent was collapsed into its column's "more" item.
      const pcol = L.cols.find(c => c.ids.includes(parentId ?? ''));
      par = pcol ? byId.get(`more:${pcol.key}`) : undefined;
    }
    if (!par) continue;
    const up = p.col.side === 'up';
    wires.push({ key: `${par.id}>${p.id}`, d: up ? wire(p, par) : wire(par, p), up, lit: lit && thread.has(p.id) });
  }

  return (
    <div className="trace" style={{ width: w, height: L.height }} onMouseLeave={() => setHover(null)}>
      <svg className="wires" width={w} height={L.height} aria-hidden="true">
        <AnimatePresence initial={false}>
          {wires.map(wr => (
            <motion.path key={wr.key} className={`wire${wr.up ? ' up' : ''}${wr.lit ? ' lit' : lit ? ' faded' : ''}`}
              initial={{ opacity: 0, d: wr.d }} animate={{ opacity: 1, d: wr.d }} exit={{ opacity: 0 }} transition={{ duration: 0.35, ease: [0.2, 0.7, 0.2, 1] }} />
          ))}
        </AnimatePresence>
      </svg>
      {L.cols.map((c, i) => {
        const [t, sub] = colTitle(c, !L.cols.some(x => x.side === 'down'));
        return (
          <div key={c.key} className={`col-h${c.side === 'up' ? ' up' : ''}`} style={{ left: L.xs[i], width: L.widths[i], top: L.headY }}>
            <b>{t}</b>{sub}
          </div>
        );
      })}
      <AnimatePresence initial={false}>
        {L.placed.map(p => {
          const s = model.ix.syms.get(p.id);
          const common = {
            initial: { opacity: 0, x: p.x, y: p.y, scale: 0.97 },
            animate: { opacity: 1, x: p.x, y: p.y, scale: 1, width: p.w, height: p.h },
            exit: { opacity: 0, scale: 0.97, transition: { duration: 0.15 } },
            transition: { type: 'spring' as const, stiffness: 380, damping: 36 },
          };
          if (p.kind === 'focus') {
            return (
              <motion.div key={p.id} className="node focus" {...common} onMouseEnter={() => setHover(null)} title={sym.qn}>
                <span className="nm">{sym.name}</span>
                <small>{sym.qn !== sym.name ? `${sym.qn.slice(0, sym.qn.length - sym.name.length).replace(/(::|\.)$/, '')} · ` : ''}{sym.module}/ · {sym.file.split('/').pop()}:{sym.line}</small>
              </motion.div>
            );
          }
          if (p.kind === 'more') {
            const key = p.col.key;
            return (
              <motion.button key={p.id} className="node more" {...common}
                onClick={() => setOpen(o => { const n = new Set(o); if (n.has(key)) n.delete(key); else n.add(key); return n; })}
                aria-expanded={open.has(key)}>{p.label}</motion.button>
            );
          }
          if (p.kind === 'tests') {
            return (
              <motion.div key={p.id} className="node tests" {...common} title={p.col.tests.map(t => model.ix.syms.get(t)?.qn).join('\n')}>
                <Icon name="test" size={14} />{p.label}
              </motion.div>
            );
          }
          const on = lit && thread.has(p.id);
          return (
            <motion.button key={p.id} className={`node${on ? ' lit' : lit ? ' faded' : ''}`} {...common}
              onMouseEnter={() => setHover(p.id)} onFocus={() => setHover(p.id)} onBlur={() => setHover(null)}
              onClick={() => go.trace(p.id)} title={`${s?.qn}\n${s?.file}:${s?.line}\nClick to trace this function`}
              aria-label={`${s?.qn}, in ${s?.module}. Trace this function`}>
              <span className="dot" style={{ background: model.colors.get(s?.module ?? '') }} aria-hidden="true" />
              <span className="nm">{p.label}</span>
              {p.w >= 196 && <span className="n">{s?.module}</span>}
            </motion.button>
          );
        })}
      </AnimatePresence>
    </div>
  );
}

/** Narrow screens: the same information as stacked lists. */
function TraceList({ model, sym, impact }: { model: Model; sym: Sym; impact: Impact }) {
  const cols = columnsOf(impact, sym.id).filter(c => c.side !== 'focus');
  const ups = cols.filter(c => c.side === 'up').reverse(), downs = cols.filter(c => c.side === 'down');
  const Section = ({ c }: { c: Col }) => {
    const [t, sub] = colTitle(c);
    return (
      <div className="sec">
        <h2>{t}<span className="num">{sub}</span></h2>
        <div className="row-list">
          {c.ids.slice(0, 30).map(id => {
            const s = model.ix.syms.get(id)!;
            return (
              <button key={id} className="row-btn" onClick={() => go.trace(id)}>
                <span className="nm mono"><span className="dot" style={{ background: model.colors.get(s.module) }} aria-hidden="true" /> {shortName(s)}</span>
                <span className="r">{s.module}</span>
              </button>
            );
          })}
          {c.ids.length > 30 && <p className="note">and {c.ids.length - 30} more</p>}
        </div>
      </div>
    );
  };
  return (
    <div>
      <div className="sec"><div className="eyebrow">You’re changing</div><div className="title mono">{sym.qn}</div></div>
      {ups.length ? ups.map(c => <Section key={c.key} c={c} />) : <div className="sec"><p className="muted">Nothing in production calls it.</p></div>}
      {downs.map(c => <Section key={c.key} c={c} />)}
    </div>
  );
}

function Rail({ model, sym, impact }: { model: Model; sym: Sym; impact: Impact }) {
  const detail = useSymbol(sym.id);
  const plan = usePlan(sym.id);
  const source = useSource(sym.id);
  const [toast, setToast] = useState<string | null>(null);

  const reached = impact.up.flatMap(h => h.prod);
  const tests = impact.up.flatMap(h => h.tests);
  const mods = new Set(reached.map(id => model.ix.syms.get(id)?.module).filter((m): m is string => !!m && m !== sym.module));
  const direct = impact.up[0]?.prod.length ?? 0;
  const maxHop = Math.max(1, ...impact.up.map(h => h.prod.length + h.tests.length));
  const planTests = plan.data?.affected_tests ?? [];
  const steps = (plan.data?.edit_order ?? []).filter(s => !s.is_test && String(s.symbol_id) !== sym.id);
  const d = detail.data;

  const brief = () => {
    const lines = [
      `## Change impact: \`${sym.qn}\` (${sym.file}:${sym.line})`,
      '',
      `Module \`${sym.module}/\`. ${direct} direct caller${direct === 1 ? '' : 's'}; reaches ${reached.length} function${reached.length === 1 ? '' : 's'} in ${mods.size + (reached.some(id => model.ix.syms.get(id)?.module === sym.module) ? 1 : 0)} module(s) within ${impact.up.length} step(s).`,
      '',
      '### Direct callers',
      ...(impact.up[0]?.prod ?? []).slice(0, 25).map(id => { const s = model.ix.syms.get(id)!; return `- \`${s.qn}\` (${s.file}:${s.line})`; }),
      '',
      `### Tests to run (${plan.data?.affected_test_count ?? tests.length})`,
      ...(planTests.length ? planTests.slice(0, 40).map(t => `- \`${t.qualified_name || t.name}\` (${t.file})`) : tests.map(id => `- \`${model.ix.syms.get(id)?.qn}\``)),
      ...(steps.length ? ['', '### Suggested edit order', ...steps.slice(0, 20).map((s, i) => `${i + 1}. \`${s.qualified_name || s.name}\` (${s.file})`)] : []),
    ];
    const text = lines.join('\n');
    const done = (ok: boolean) => { setToast(ok ? 'Copied a change brief for your agent' : 'Couldn’t copy: the browser blocked clipboard access'); setTimeout(() => setToast(null), 2400); };
    if (navigator.clipboard) navigator.clipboard.writeText(text).then(() => done(true), () => done(false)); else done(false);
  };

  return (
    <>
      <div className="sec">
        <div className="eyebrow"><span className="dot" style={{ background: model.colors.get(sym.module) }} aria-hidden="true" />{sym.module}/ · {sym.kind}</div>
        <h1 className="title mono">{sym.qn}</h1>
        <div className="muted mono" style={{ fontSize: 12, marginTop: 4 }}>{sym.file}:{sym.line}</div>
        <p className="lede">
          {reached.length
            ? <>Changing it reaches <b>{reached.length} function{reached.length === 1 ? '' : 's'}</b>{mods.size ? <> across <b>{mods.size} other module{mods.size === 1 ? '' : 's'}</b></> : null} within {impact.up.length} step{impact.up.length === 1 ? '' : 's'}, and <b>{tests.length ? `${tests.length} test${tests.length === 1 ? '' : 's'}` : 'no tests'}</b> call into that path.</>
            : d?.symbol.is_dead ? <>Nothing calls it. It may be unused, so check before you spend time on it.</>
            : <>Nothing in production calls it directly. It is probably an entry point (a command, handler or test hook), so a change stays local.</>}
        </p>
        {d?.description && <p className="note">{d.description}</p>}
        <div className="stats">
          <div><b className={direct >= 10 ? 'hot' : ''}>{direct}</b><span>direct callers</span></div>
          <div><b>{reached.length}</b><span>reached</span></div>
          <div><b className={tests.length ? 'ok' : 'bad'}>{tests.length}</b><span>tests</span></div>
        </div>
        <div className="actions">
          <button className="btn primary" onClick={brief}><Icon name="copy" />Copy brief for agent</button>
          {d?.symbol.absolute_path && (
            <a className="btn" href={`vscode://file${d.symbol.absolute_path.startsWith('/') ? '' : '/'}${d.symbol.absolute_path}:${sym.line}`}><Icon name="editor" />Open in editor</a>
          )}
          <button className="btn ghost" onClick={() => go.map({ file: sym.file })}><Icon name="map" />On the map</button>
        </div>
      </div>

      {impact.up.length > 0 && (
        <div className="sec">
          <h2>How far a change travels</h2>
          <div className="bars">
            {impact.up.map((hop, i) => (
              <div key={i} style={{ display: 'contents' }}>
                <div className="bar"><span>{i === 0 ? 'Direct callers' : `${i + 1} steps away`}</span><span className="track"><span className="fill" style={{ width: `${(hop.prod.length / maxHop) * 100}%`, display: 'block' }} /></span><span className="num">{hop.prod.length}</span></div>
                {hop.tests.length > 0 && <div className="bar"><span className="muted">tests</span><span className="track"><span className="fill test" style={{ width: `${(hop.tests.length / maxHop) * 100}%`, display: 'block' }} /></span><span className="num">{hop.tests.length}</span></div>}
              </div>
            ))}
          </div>
        </div>
      )}

      <div className="sec">
        <h2>Tests to run<span className="num">{plan.data ? plan.data.affected_test_count : ''}</span></h2>
        {plan.isLoading ? <div className="skel" style={{ height: 60 }} /> : plan.error ? <p className="note" style={{ marginTop: 0 }}>The test plan couldn’t be loaded ({plan.error.message}).</p> : planTests.length ? (
          <div className="row-list">
            {planTests.slice(0, 8).map(t => (
              <div key={`${t.file}:${t.qualified_name}`} className="row-btn" style={{ cursor: 'default' }}>
                <span className="nm mono" style={{ color: 'var(--test)' }}>{t.name}</span><span className="sub">{t.file}</span>
              </div>
            ))}
            {(plan.data?.affected_test_count ?? 0) > 8 && <p className="note" style={{ margin: '4px 8px 0' }}>and {(plan.data?.affected_test_count ?? 0) - 8} more (the copied brief lists up to 40)</p>}
          </div>
        ) : <p className="note" style={{ marginTop: 0 }}>No test reaches this function. Consider adding one before you change it.</p>}
        {planTests.length > 0 && <p className="note">Counts tests at any distance; the picture shows the nearest {impact.up.length} step{impact.up.length === 1 ? '' : 's'}.</p>}
      </div>

      {steps.length > 0 && (
        <div className="sec">
          <h2>Suggested edit order<span className="num">{steps.length}</span></h2>
          <ol className="steps">
            {steps.slice(0, 8).map(s => (
              <li key={s.step}>
                <button className="row-btn" style={{ gridTemplateColumns: 'minmax(0,1fr)' }} onClick={() => go.trace(String(s.symbol_id))}>
                  <span className="nm mono">{s.qualified_name || s.name}</span>
                </button>
              </li>
            ))}
          </ol>
          <p className="note">Change the function first, then its callers from nearest to furthest.</p>
        </div>
      )}

      <div className="sec">
        <h2>Source<span className="num">{source.data ? `${source.data.line_end - source.data.line_start + 1} lines` : ''}</span></h2>
        {source.isLoading ? <div className="skel" style={{ height: 120 }} /> : source.data ? (
          <div className="code" tabIndex={0} role="region" aria-label={`Source of ${sym.qn}`}>
            {source.data.code.split('\n').slice(0, 400).map((ln, i) => (
              <div key={i}><i>{source.data!.line_start + i}</i><span>{highlight(ln, langOf(sym.file))}</span></div>
            ))}
          </div>
        ) : <p className="note" style={{ marginTop: 0 }}>Source isn’t available for this function.</p>}
      </div>
      {toast && <div className="toast" role="status">{toast}</div>}
    </>
  );
}

function Landing({ model, onSearch }: { model: Model; onSearch: () => void }) {
  const picks = useMemo(() => {
    const cands = [...model.ix.callers].map(([id, cs]) => ({ id, n: cs.size, s: model.ix.syms.get(id) }))
      .filter(x => x.s && x.s.scope === 'prod' && !IGNORE.has(x.s.name)).sort((a, b) => b.n - a.n).slice(0, 40);
    return cands.map(c => {
      const imp = impactOf(model.ix, c.id, 3, 0);
      const reached = imp.up.flatMap(h => h.prod);
      const mods = new Set(reached.map(r => model.ix.syms.get(r)?.module));
      return { ...c, reached: reached.length, mods: mods.size, tests: imp.up.flatMap(h => h.tests).length };
    }).sort((a, b) => b.reached - a.reached).slice(0, 6);
  }, [model.ix]);
  return (
    <div className="canvas" style={{ height: '100%' }}>
      <div className="hero">
        <div className="hero-in">
          <h1>What breaks if I change <em>this function</em>?</h1>
          <p>Pick a function to see everything that calls it, step by step, the tests that cover it, and a safe order to make the edit in.</p>
          <div className="field">
            <Icon name="search" size={18} />
            <input readOnly placeholder="Search for a function…" aria-label="Search for a function" onFocus={onSearch} onClick={onSearch} />
          </div>
          <h2>Furthest-reaching functions in this codebase</h2>
          <div className="suggest">
            {picks.map(p => (
              <button key={p.id} className="sug" onClick={() => go.trace(p.id)}>
                <b>{p.s!.qn}</b>
                <span>reaches {p.reached} functions in {p.mods} module{p.mods === 1 ? '' : 's'} · {p.tests} tests</span>
              </button>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
