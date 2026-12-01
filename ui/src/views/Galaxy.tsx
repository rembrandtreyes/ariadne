// Galaxy: every symbol and every resolved call, drawn with WebGL. Modules form clusters; dot size is the
// number of callers. Hover shows a neighbourhood; selecting a symbol plays its blast radius hop by hop.
import { useEffect, useMemo, useRef, useState } from 'react';
import Graph from 'graphology';
import Sigma from 'sigma';
import forceAtlas2 from 'graphology-layout-forceatlas2';
import type { NodeDisplayData, PartialButFor } from 'sigma/types';
import type { Settings } from 'sigma/settings';
import { useFiles, useGraph, useSymbol, type FileMetrics, type GraphData } from '../api';
import { usePrefs } from '../lib/app-state';
import { cssVar, modulePalette } from '../lib/palette';
import { Icon } from '../components/icons';

type NodeAttrs = { x: number; y: number; size: number; color: string; label: string; module: string; file: string; kind: string; callers: number; scope: string };
type EdgeAttrs = { size: number; weight: number };
type G = Graph<NodeAttrs, EdgeAttrs>;
type Blast = { levels: Map<string, number>; reveal: number; max: number; counts: number[] };
type UIState = { hovered: string | null; selected: string | null; neighbors: Set<string>; isolate: string | null; blast: Blast | null };

const MAX_HOPS = 4;
const LAYOUT_FRAMES = 160;
const ITER_PER_FRAME = 3;

function rng(seed: number) {
  return () => { seed = (seed * 16807) % 2147483647; return (seed - 1) / 2147483646; };
}

function buildGraph(data: GraphData, files: Map<string, FileMetrics>, includeTests: boolean, dark: boolean) {
  const keep = new Map<string, { n: GraphData['nodes'][number]; f: FileMetrics }>();
  for (const n of data.nodes) {
    const f = files.get(n.file);
    if (!f || n.name.startsWith('<')) continue;
    if (f.scope === 'prod' || (includeTests && f.scope === 'test')) keep.set(n.id, { n, f });
  }
  const indeg = new Map<string, number>();
  const edges: [string, string][] = [];
  const seen = new Set<string>();
  for (const e of data.edges) {
    if (e.source === e.target || !keep.has(e.source) || !keep.has(e.target)) continue;
    const k = `${e.source}>${e.target}`;
    if (seen.has(k)) continue;
    seen.add(k);
    edges.push([e.source, e.target]);
    indeg.set(e.target, (indeg.get(e.target) ?? 0) + 1);
  }
  const byModule = new Map<string, number>();
  for (const { f } of keep.values()) byModule.set(f.module, (byModule.get(f.module) ?? 0) + 1);
  const modules = [...byModule].map(([name, size]) => ({ name, size })).sort((a, b) => b.size - a.size);
  const colors = modulePalette(modules, dark);
  const angle = new Map(modules.map((m, i) => [m.name, (i / modules.length) * Math.PI * 2]));
  const rand = rng(42);
  const g: G = new Graph<NodeAttrs, EdgeAttrs>({ type: 'directed', allowSelfLoops: false });
  for (const [id, { n, f }] of keep) {
    const a = angle.get(f.module) ?? 0;
    const spread = 6 * Math.sqrt(byModule.get(f.module) ?? 1);
    const r = Math.sqrt(rand()) * spread, t = rand() * Math.PI * 2;
    const callers = indeg.get(id) ?? 0;
    g.addNode(id, {
      x: Math.cos(a) * 100 + Math.cos(t) * r, y: Math.sin(a) * 100 + Math.sin(t) * r,
      size: Math.min(16, 1.8 + 1.5 * Math.sqrt(callers)), color: colors.get(f.module) ?? '#888',
      label: n.name, module: f.module, file: n.file, kind: n.kind, callers, scope: f.scope,
    });
  }
  // Calls inside a module pull harder than calls across modules, so each module settles into its own cluster.
  for (const [s, t] of edges) g.addDirectedEdge(s, t, { size: 0.6, weight: g.getNodeAttribute(s, 'module') === g.getNodeAttribute(t, 'module') ? 5 : 0.35 });
  return { graph: g, modules, colors };
}

/** Hover label: a quiet card next to the node instead of sigma's default white box. */
function makeHoverDrawer(panel: string, line: string, ink: string) {
  return (ctx: CanvasRenderingContext2D, d: PartialButFor<NodeDisplayData, 'x' | 'y' | 'size' | 'label' | 'color'>) => {
    ctx.beginPath(); ctx.arc(d.x, d.y, d.size + 3, 0, Math.PI * 2); ctx.strokeStyle = ink; ctx.lineWidth = 1.5; ctx.stroke();
    if (!d.label) return;
    ctx.font = '500 12px "IBM Plex Mono", monospace';
    const w = ctx.measureText(d.label).width + 14, h = 24, x = d.x + d.size + 7, y = d.y - h / 2;
    ctx.beginPath(); ctx.roundRect(x, y, w, h, 6); ctx.fillStyle = panel; ctx.fill(); ctx.strokeStyle = line; ctx.lineWidth = 1; ctx.stroke();
    ctx.fillStyle = ink; ctx.fillText(d.label, x + 7, d.y + 4);
  };
}

export default function Galaxy() {
  const { scope, theme } = usePrefs();
  const dark = theme === 'dark';
  const graphQ = useGraph();
  const filesQ = useFiles('all');
  const container = useRef<HTMLDivElement>(null);
  const sigmaRef = useRef<Sigma<NodeAttrs, EdgeAttrs> | null>(null);
  const state = useRef<UIState>({ hovered: null, selected: null, neighbors: new Set(), isolate: null, blast: null });
  const [selected, setSelected] = useState<string | null>(null);
  const [isolate, setIsolate] = useState<string | null>(null);
  const [blast, setBlast] = useState<Blast | null>(null);
  const [progress, setProgress] = useState(0);
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const blastTimer = useRef(0);
  useEffect(() => () => clearTimeout(blastTimer.current), []);

  const built = useMemo(() => {
    if (!graphQ.data || !filesQ.data) return null;
    const files = new Map(filesQ.data.files.map(f => [f.path, f]));
    return buildGraph(graphQ.data, files, scope === 'all', dark);
  }, [graphQ.data, filesQ.data, scope, dark]);

  // Mount sigma, run the layout progressively so the galaxy visibly settles.
  useEffect(() => {
    if (!built || !container.current) return undefined;
    const { graph } = built;
    const c = { dim: dark ? '#1a1e28' : '#e3e6ec', edge: dark ? '#1d2231' : '#dde1e8', ink: cssVar('--ink'), ink2: cssVar('--ink-2'), panel: cssVar('--panel'), line: cssVar('--line-2'), thread: cssVar('--thread') };
    const hop = dark ? ['#ffffff', '#ff6b70', '#f59e4a', '#e3cf55', '#c8c3a0'] : ['#12141a', '#d1343b', '#d0701a', '#a68f06', '#8a8566'];
    const settings: Partial<Settings<NodeAttrs, EdgeAttrs>> = {
      defaultEdgeColor: c.edge, labelColor: { color: c.ink2 }, labelFont: '"IBM Plex Mono", monospace', labelSize: 11.5, labelWeight: '500',
      labelDensity: 0.55, labelGridCellSize: 110, labelRenderedSizeThreshold: 9, zIndex: true, minCameraRatio: 0.04, maxCameraRatio: 4,
      allowInvalidContainer: true, hideEdgesOnMove: graph.size > 20000, defaultDrawNodeHover: makeHoverDrawer(c.panel, c.line, c.ink),
      nodeReducer: (node, data) => {
        const s = state.current;
        const res: Partial<NodeDisplayData> = { ...data };
        if (s.blast) {
          const lvl = s.blast.levels.get(node);
          if (lvl === 0) { res.color = hop[0]; res.size = data.size * 1.4 + 3; res.forceLabel = true; res.zIndex = 4; }
          else if (lvl !== undefined && lvl <= s.blast.reveal) { res.color = hop[Math.min(lvl, 4)]; res.zIndex = 3; res.forceLabel = lvl === 1 && data.size > 3.5; }
          else { res.color = c.dim; res.label = ''; res.zIndex = 0; }
          return res;
        }
        const focus = s.hovered ?? s.selected;
        if (focus) {
          if (node === focus) { res.highlighted = true; res.forceLabel = true; res.zIndex = 4; }
          else if (s.neighbors.has(node)) { res.forceLabel = s.neighbors.size <= 24; res.zIndex = 3; }
          else { res.color = c.dim; res.label = ''; res.zIndex = 0; }
        } else if (s.isolate && data.module !== s.isolate) { res.color = c.dim; res.label = ''; }
        return res;
      },
      edgeReducer: (edge, data) => {
        const s = state.current;
        const [src, tgt] = graph.extremities(edge);
        if (s.blast) {
          const a = s.blast.levels.get(src), b = s.blast.levels.get(tgt);
          if (a !== undefined && b !== undefined && a === b + 1 && a <= s.blast.reveal) return { ...data, color: hop[Math.min(a, 4)], size: 1.3, zIndex: 2 };
          return { ...data, hidden: true };
        }
        const focus = s.hovered ?? s.selected;
        if (focus) {
          if (tgt === focus) return { ...data, color: c.thread, size: 1.4, zIndex: 2 };
          if (src === focus) return { ...data, color: c.ink2, size: 1.1, zIndex: 1 };
          return { ...data, hidden: true };
        }
        if (s.isolate) {
          const m = graph.getNodeAttribute(src, 'module'), n = graph.getNodeAttribute(tgt, 'module');
          if (m !== s.isolate && n !== s.isolate) return { ...data, hidden: true };
        }
        return data;
      },
    };
    const renderer = new Sigma<NodeAttrs, EdgeAttrs>(graph, container.current, settings);
    sigmaRef.current = renderer;
    const neighborsOf = (n: string) => new Set(graph.neighbors(n));
    renderer.on('enterNode', ({ node }) => { state.current.hovered = node; state.current.neighbors = neighborsOf(node); renderer.refresh({ skipIndexation: true }); container.current?.style.setProperty('cursor', 'pointer'); });
    renderer.on('leaveNode', () => {
      const s = state.current; s.hovered = null; s.neighbors = s.selected ? neighborsOf(s.selected) : new Set();
      renderer.refresh({ skipIndexation: true }); container.current?.style.setProperty('cursor', 'default');
    });
    renderer.on('clickNode', ({ node }) => setSelected(node));
    renderer.on('clickStage', () => { setSelected(null); });

    // LinLog mode pulls tightly connected groups together, so modules read as distinct clusters.
    const fa2 = { ...forceAtlas2.inferSettings(graph), barnesHutOptimize: graph.order > 400, linLogMode: true, scalingRatio: 2, gravity: 0.6, slowDown: 4, outboundAttractionDistribution: true, edgeWeightInfluence: 1 };
    let frame = 0, raf = 0;
    const step = () => {
      forceAtlas2.assign(graph, { iterations: ITER_PER_FRAME, settings: fa2, getEdgeWeight: 'weight' });
      frame += 1;
      if (frame % 8 === 0) setProgress(frame / LAYOUT_FRAMES);
      if (frame < LAYOUT_FRAMES) raf = requestAnimationFrame(step); else setProgress(1);
    };
    raf = requestAnimationFrame(step);
    return () => { cancelAnimationFrame(raf); renderer.kill(); sigmaRef.current = null; };
  }, [built, dark]);

  // Selection changes: neighbourhood focus, camera move, and blast reset.
  useEffect(() => {
    const r = sigmaRef.current;
    state.current.selected = selected;
    state.current.neighbors = selected && built ? new Set(built.graph.neighbors(selected)) : new Set();
    clearTimeout(blastTimer.current);
    state.current.blast = null;
    setBlast(null);
    if (r && selected) {
      const d = r.getNodeDisplayData(selected);
      if (d) void r.getCamera().animate({ x: d.x, y: d.y, ratio: Math.min(r.getCamera().ratio, 0.55) }, { duration: 650 });
    }
    r?.refresh({ skipIndexation: true });
  }, [selected, built]);

  useEffect(() => { state.current.isolate = isolate; sigmaRef.current?.refresh({ skipIndexation: true }); }, [isolate]);

  // Blast radius animation: breadth-first over callers, revealed one hop at a time.
  const playBlast = () => {
    if (!built || !selected) return;
    const g = built.graph;
    const levels = new Map<string, number>([[selected, 0]]);
    let frontier = [selected];
    const counts: number[] = [];
    for (let d = 1; d <= MAX_HOPS && frontier.length; d++) {
      const next: string[] = [];
      for (const n of frontier) for (const caller of g.inNeighbors(n)) if (!levels.has(caller)) { levels.set(caller, d); next.push(caller); }
      if (next.length) counts.push(next.length);
      frontier = next;
    }
    const b: Blast = { levels, reveal: 0, max: counts.length, counts };
    state.current.blast = b;
    setBlast({ ...b });
    // Frame every affected symbol: camera coordinates are the normalised display coordinates.
    const r = sigmaRef.current;
    if (r) {
      let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
      for (const n of levels.keys()) { const d = r.getNodeDisplayData(n); if (d) { x0 = Math.min(x0, d.x); y0 = Math.min(y0, d.y); x1 = Math.max(x1, d.x); y1 = Math.max(y1, d.y); } }
      if (Number.isFinite(x0)) void r.getCamera().animate({ x: (x0 + x1) / 2, y: (y0 + y1) / 2, ratio: Math.min(1.1, Math.max(0.12, Math.max(x1 - x0, y1 - y0) * 1.5)) }, { duration: 700 });
    }
    clearTimeout(blastTimer.current);
    let k = 0;
    const tick = () => {
      k += 1; b.reveal = k; setBlast({ ...b });
      sigmaRef.current?.refresh({ skipIndexation: true });
      if (k < b.max) blastTimer.current = window.setTimeout(tick, 520);
    };
    blastTimer.current = window.setTimeout(tick, 380);
  };

  const results = useMemo(() => {
    const t = query.trim().toLowerCase();
    if (!built || t.length < 2) return [];
    const out: { id: string; a: NodeAttrs }[] = [];
    built.graph.forEachNode((id, a) => { if (a.label.toLowerCase().includes(t)) out.push({ id, a }); });
    return out.sort((x, y) => Number(y.a.label.toLowerCase() === t) - Number(x.a.label.toLowerCase() === t) || y.a.callers - x.a.callers).slice(0, 8);
  }, [query, built]);

  const err = graphQ.error ?? filesQ.error;
  const sel = selected && built ? built.graph.getNodeAttributes(selected) : null;
  const counts = built ? { nodes: built.graph.order, edges: built.graph.size } : null;

  return (
    <div className="view">
      <div ref={container} style={{ position: 'absolute', inset: 0 }} aria-label="Call graph of every symbol" role="img" />
      {err && <div className="error"><div><b>The graph could not load</b>{err.message}</div></div>}
      {!err && !built && <div className="loading">Loading the call graph…</div>}
      {progress < 1 && built && <div className="progress" aria-hidden="true"><i style={{ width: `${progress * 100}%` }} /></div>}
      <div className="hud">
        <h1>Every function, every call</h1>
        <p>Clusters are modules; bigger dots have more callers. Hover a dot to see what it touches, click it to watch a change ripple outward.</p>
        {counts && <span className="pill num">{counts.nodes.toLocaleString()} symbols · {counts.edges.toLocaleString()} calls · {scope === 'all' ? 'with tests' : 'production'}</span>}
      </div>
      <div className="tools">
        <div className="search">
          <Icon name="search" />
          <input value={query} placeholder="Find a function…" aria-label="Find a function" onChange={e => { setQuery(e.target.value); setActive(0); }}
            onKeyDown={e => {
              if (e.key === 'ArrowDown') { e.preventDefault(); setActive(a => Math.min(a + 1, results.length - 1)); }
              if (e.key === 'ArrowUp') { e.preventDefault(); setActive(a => Math.max(a - 1, 0)); }
              if (e.key === 'Enter' && results[active]) { setSelected(results[active].id); setQuery(''); }
              if (e.key === 'Escape') setQuery('');
            }} />
          {results.length > 0 && (
            <div className="results" role="listbox">
              {results.map((r, i) => (
                <button key={r.id} role="option" aria-selected={i === active} onMouseEnter={() => setActive(i)} onClick={() => { setSelected(r.id); setQuery(''); }}>
                  <i className="dot" style={{ background: r.a.color }} /><span className="nm">{r.a.label}</span><span className="dim num">{r.a.callers}</span>
                </button>
              ))}
            </div>
          )}
        </div>
      </div>
      {built && (
        <div className="legend" role="group" aria-label="Modules">
          {built.modules.slice(0, 14).map(m => (
            <button key={m.name} className="chip" aria-pressed={isolate === m.name} onClick={() => setIsolate(v => (v === m.name ? null : m.name))}>
              <i className="dot" style={{ background: built.colors.get(m.name) }} />{m.name}<span className="n">{m.size}</span>
            </button>
          ))}
        </div>
      )}
      {sel && selected && <Inspector id={selected} a={sel} blast={blast} onBlast={playBlast} onClose={() => setSelected(null)} color={sel.color} />}
    </div>
  );
}

function Inspector({ id, a, blast, onBlast, onClose, color }: { id: string; a: NodeAttrs; blast: Blast | null; onBlast: () => void; onClose: () => void; color: string }) {
  const { data } = useSymbol(id);
  const hopColors = ['#ff6b70', '#f59e4a', '#e3cf55', '#c8c3a0'];
  const total = blast ? blast.counts.reduce((x, y) => x + y, 0) : 0;
  const max = blast ? Math.max(1, ...blast.counts) : 1;
  return (
    <aside className="panel" aria-label={`Details for ${a.label}`}>
      <button className="close" aria-label="Close" onClick={onClose}><Icon name="close" /></button>
      <header>
        <div className="k"><i className="dot" style={{ background: color }} /><span>{a.kind} in {a.module}/</span></div>
        <h2>{data?.symbol.qualified_name ?? a.label}</h2>
        <div className="dim mono" style={{ fontSize: 12.5, marginTop: 4, overflowWrap: 'anywhere' }}>{a.file}{data ? `:${data.symbol.line_start}` : ''}</div>
      </header>
      <div className="body">
        <div className="stats">
          <div><b>{data ? data.metrics.callers_prod : a.callers}</b><span>callers</span></div>
          <div><b>{data ? data.metrics.callees : '–'}</b><span>calls</span></div>
          <div><b style={{ color: data && data.blast.prod >= 20 ? 'var(--red)' : undefined }}>{data ? data.blast.prod : '–'}</b><span>blast (prod)</span></div>
        </div>
        <button className="btn pri" aria-pressed={!!blast} onClick={onBlast}><Icon name="ripple" /> {blast ? 'Replay blast radius' : 'Show blast radius'}</button>
        {blast && (
          <div className="hops" aria-live="polite">
            {blast.counts.map((n, i) => (
              <div className="hop" key={i} style={{ opacity: i < blast.reveal ? 1 : 0.3 }}>
                <span className="dim">{i + 1} hop{i ? 's' : ''}</span>
                <span className="bar"><i style={{ width: `${(n / max) * 100}%`, background: hopColors[i] }} /></span>
                <span className="num">{n} {n === 1 ? 'symbol' : 'symbols'}</span>
              </div>
            ))}
            <span className="dim" style={{ fontSize: 12.5 }}>{total} symbols could be affected by a change here.</span>
          </div>
        )}
        {data?.description && <p className="desc">{data.description}</p>}
      </div>
    </aside>
  );
}
