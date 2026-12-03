// Map: "How is this codebase built, and where is the risk?"
// A caption says what the picture is and how to read it. Rows are dependency layers (entry points at the
// top, foundations at the bottom; calls flow down). Each module is a box of its files, sized by lines and
// heated by change risk. "Start here" lists what stands out; clicking one shows its evidence on the map.
import { useMemo, useRef, useState } from 'react';
import { hierarchy, treemap, treemapSquarify } from 'd3-hierarchy';
import { useFile, type FileMetrics } from '../api';
import { cardProps } from '../components/HoverCard';
import { Icon } from '../components/icons';
import { go } from '../lib/app-state';
import type { Finding, Highlight } from '../lib/findings';
import { layeredLayout, type Box } from '../lib/layered';
import type { Model } from '../lib/model';
import { useSize } from '../lib/use-size';

const HEAD_H = 30;

function heat(f: FileMetrics, threshold: number): number {
  const r = f.risk / Math.max(0.01, threshold);
  return r >= 1 ? 4 : r >= 0.5 ? 3 : r >= 0.25 ? 2 : r >= 0.1 ? 1 : 0;
}
const base = (p: string) => p.split('/').pop() ?? p;
const layerName = (i: number, n: number) => (i === 0 ? 'Entry points' : i === n - 1 ? 'Foundation' : `Layer ${i + 1} of ${n}`);
const RISK_TEXT = ['Low change risk', 'Some change risk', 'Some change risk', 'Higher than average change risk', 'Hotspot: changes often, and much of the code depends on it'];
const plural = (n: number, w: string) => `${n.toLocaleString()} ${w}${n === 1 ? '' : 's'}`;

type Tile = { f: FileMetrics; x: number; y: number; w: number; h: number; heat: number };
function tilesFor(files: FileMetrics[], w: number, h: number, threshold: number): Tile[] {
  if (w <= 4 || h <= 4 || !files.length) return [];
  const root = hierarchy<{ f?: FileMetrics; children?: { f: FileMetrics }[] }>({ children: files.map(f => ({ f })) })
    .sum(d => (d.f ? Math.max(20, d.f.lines) : 0))
    .sort((a, b) => (b.value ?? 0) - (a.value ?? 0));
  treemap<{ f?: FileMetrics }>().tile(treemapSquarify.ratio(1.3)).size([w, h]).paddingInner(2).round(true)(root);
  return root.leaves().map(l => {
    const n = l as unknown as { x0: number; y0: number; x1: number; y1: number; data: { f: FileMetrics } };
    return { f: n.data.f, x: n.x0, y: n.y0, w: n.x1 - n.x0, h: n.y1 - n.y0, heat: heat(n.data.f, threshold) };
  });
}

export default function MapView({ model, params }: { model: Model; params: URLSearchParams }) {
  const canvas = useRef<HTMLDivElement>(null);
  const size = useSize(canvas);
  const selFile = params.get('file');
  const selModule = params.get('module');
  const [hoverFinding, setHoverFinding] = useState<Finding | null>(null);
  const [pinned, setPinned] = useState<string | null>(null);
  const [hoverModule, setHoverModule] = useState<string | null>(null);

  const pinnedF = model.findings.find(f => f.id === pinned) ?? null;
  const moduleHL = (m: string): Highlight => ({
    modules: [m, ...model.arch.edges.filter(e => e.from === m || e.to === m).map(e => (e.from === m ? e.to : e.from))],
    edges: model.arch.edges.filter(e => e.from === m || e.to === m).map(e => [e.from, e.to]),
  });
  const fileModule = selFile ? model.allFiles.find(f => f.path === selFile)?.module : undefined;
  const hl: Highlight | null = hoverFinding?.highlight ?? (hoverModule ? moduleHL(hoverModule) : null) ?? pinnedF?.highlight
    ?? (selModule ? moduleHL(selModule) : selFile ? { files: [selFile], modules: fileModule ? [fileModule] : [] } : null);

  const narrow = size.w > 0 && size.w < 720;
  return (
    <div className="stage">
      <div className="canvas">
        <MapCaption model={model} narrow={narrow} />
        <div className="scroller" ref={canvas} role="region" aria-label="Codebase map">
          {size.w > 0 && (narrow
            ? <Stacked model={model} w={size.w} selFile={selFile} />
            : <Layered model={model} w={size.w} h={size.h} hl={hl} selFile={selFile} selModule={selModule} onHoverModule={setHoverModule} />)}
        </div>
      </div>
      <aside className="rail" aria-label={selFile ? 'File details' : selModule ? 'Module details' : 'Findings'}>
        {selFile ? <FilePanel model={model} path={selFile} />
          : selModule ? <ModulePanel model={model} name={selModule} />
          : <Findings model={model} pinned={pinned} onPin={setPinned} onHover={setHoverFinding} />}
      </aside>
    </div>
  );
}

function Layered({ model, w, h, hl, selFile, selModule, onHoverModule }: {
  model: Model; w: number; h: number; hl: Highlight | null; selFile: string | null; selModule: string | null; onHoverModule: (m: string | null) => void;
}) {
  const { arch, files, threshold } = model;
  const L = useMemo(() => {
    const n = Math.max(1, arch.layers.length);
    const rowH = Math.max(128, Math.min(230, (h - 24) / n));
    const boxH = rowH - 40;
    const avail = w - 80, MIN = 96;
    // Width grows with lines (sub-linearly, so small modules stay legible). One scale for every row keeps
    // sizes comparable across layers; find the largest scale at which the fullest row still fits.
    const raw = (lines: number) => Math.pow(Math.max(40, lines), 0.62);
    const rows = arch.layers.map(l => arch.modules.filter(m => m.layer === l.index));
    const fits = (k: number) => rows.every(r => r.reduce((a, m) => a + Math.max(MIN, raw(m.lines) * k), 0) + 28 * Math.max(0, r.length - 1) <= avail);
    let lo = 0, hi = 50;
    for (let i = 0; i < 40; i++) { const mid = (lo + hi) / 2; if (fits(mid)) lo = mid; else hi = mid; }
    return layeredLayout(arch, w, rowH, boxH, m => Math.max(MIN, raw(m.lines) * lo));
  }, [arch, w, h]);

  const byModule = useMemo(() => {
    const g = new Map<string, FileMetrics[]>();
    for (const f of files) (g.get(f.module) ?? g.set(f.module, []).get(f.module)!).push(f);
    return g;
  }, [files]);
  const tiles = useMemo(() => {
    const t = new Map<string, Tile[]>();
    for (const [name, b] of L.boxes) t.set(name, tilesFor(byModule.get(name) ?? [], b.w - 12, b.h - HEAD_H - 6, threshold));
    return t;
  }, [L, byModule, threshold]);

  const hlFiles = new Set(hl?.files ?? []);
  const hlMods = new Set([...(hl?.modules ?? []), ...[...hlFiles].map(p => model.allFiles.find(f => f.path === p)?.module).filter((m): m is string => !!m)]);
  const hlEdges = new Set((hl?.edges ?? []).map(([a, b]) => `${a}>${b}`));
  const maxCalls = Math.max(1, ...arch.edges.map(e => e.calls));
  const tileCenter = (path: string): [number, number] | null => {
    const f = model.allFiles.find(x => x.path === path);
    const b = f && L.boxes.get(f.module);
    const t = f && tiles.get(f.module)?.find(x => x.f.path === path);
    return b && t ? [b.x + 6 + t.x + t.w / 2, b.y + HEAD_H + t.y + t.h / 2] : null;
  };
  const centerOf = (b: Box): [number, number] => [b.x + b.w / 2, b.y + b.h / 2];

  return (
    <>
      <div className="map" style={{ width: w, height: L.height + 8 }}>
        {L.rows.map((r, i) => (
          <div key={r.index}>
            {i > 0 && <div className="lane-rule" style={{ top: r.y }} />}
            {(i === 0 || i === L.rows.length - 1) && <div className="lane-label" style={{ top: r.y + 6 }}>{layerName(i, L.rows.length)}</div>}
          </div>
        ))}
        <svg className="edges" width={w} height={L.height} aria-hidden="true">
          <defs>
            {(['n', 'lit', 'risk'] as const).map(k => (
              <marker key={k} id={`ah-${k}`} viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                <path d="M0,1 L9,5 L0,9 z" fill={k === 'lit' ? 'var(--thread)' : k === 'risk' ? 'var(--risk)' : 'var(--edge-2)'} />
              </marker>
            ))}
          </defs>
          {L.rows.length > 1 && (
            // The direction of the layering, down the left gutter: entry points call toward the foundation.
            <path d={`M20,${L.rows[0]!.y + 28} V${L.rows[L.rows.length - 1]!.y - 6}`} stroke="var(--line-3)" strokeWidth={1.5} markerEnd="url(#ah-n)" />
          )}
          {L.edges.map(e => {
            const key = `${e.from}>${e.to}`;
            const on = hlEdges.has(key);
            // At rest only the main trunks and loops are drawn; every link of a module appears when it's in focus.
            if (!on && e.kind !== 'cycle' && e.calls < Math.max(3, maxCalls * 0.3)) return null;
            const bad = e.kind !== 'down';
            const sw = 1 + 3.2 * Math.sqrt(e.calls / maxCalls);
            return (
              <g key={key} opacity={hl && !on ? 0.18 : 1}>
                <path d={e.d} fill="none" stroke={on ? 'var(--thread)' : bad ? 'var(--risk)' : 'var(--edge)'} strokeWidth={on ? sw + 0.6 : sw}
                  strokeDasharray={bad ? '5 4' : undefined} markerEnd={`url(#ah-${on ? 'lit' : bad ? 'risk' : 'n'})`} strokeLinecap="round" />
                {on && (
                  <g transform={`translate(${e.label.x},${e.label.y})`}>
                    <rect x={-17} y={-10} width={34} height={18} rx={9} fill="var(--panel)" stroke="var(--thread-line)" />
                    <text textAnchor="middle" y={3} fontSize={11} fill="var(--ink)" className="num">{e.calls}</text>
                  </g>
                )}
              </g>
            );
          })}
          {(hl?.arrows ?? []).map(a => {
            const from = tileCenter(a.file), tb = L.boxes.get(a.to);
            if (!from || !tb) return null;
            const [x2, y2] = centerOf(tb);
            const mx = (from[0] + x2) / 2, my = Math.min(from[1], y2) - 50;
            return <path key={`${a.file}>${a.to}`} d={`M${from[0]},${from[1]} Q${mx},${my} ${x2},${y2 - tb.h / 2 + 8}`} fill="none" stroke="var(--thread)" strokeWidth={1.8} strokeDasharray="4 4" markerEnd="url(#ah-lit)" />;
          })}
        </svg>
        {[...L.boxes].map(([name, b]) => {
          const m = arch.modules.find(x => x.name === name)!;
          const on = hlMods.has(name) || selModule === name;
          const ts = tiles.get(name) ?? [];
          const hot = ts.filter(t => t.heat >= 4).length;
          return (
            <section key={name} className={`mod${hl && !on ? ' dim' : ''}${selModule === name ? ' on' : ''}${m.in_cycle ? ' cycle' : ''}`}
              style={{ left: b.x, top: b.y, width: b.w, height: b.h }} aria-label={`${name} module`}
              onMouseEnter={() => onHoverModule(name)} onMouseLeave={() => onHoverModule(null)}>
              <button className="mod-h" onClick={() => go.map({ module: name })} aria-label={`${name}: ${m.files} files, ${m.lines} lines. Show module details`}
                {...cardProps({
                  title: `${name}/`,
                  lines: [`${plural(m.files, 'file')} · ${plural(m.lines, 'line')}`, `Used by ${plural(arch.edges.filter(e => e.to === name).length, 'module')} · uses ${arch.edges.filter(e => e.from === name).length}`, ...(m.in_cycle ? ['In a loop: it and another module call each other'] : [])],
                  action: 'Click for its connections and files',
                })}>
                <span className="dot" style={{ background: model.colors.get(name) }} aria-hidden="true" />
                <span className="nm">{name}</span>
                {m.in_cycle && <span className="warn">loop</span>}
                <span className="meta num">{b.w > 210 ? `${m.files} files · ${(m.lines / 1000).toFixed(1)}k lines` : b.w > 150 ? `${m.files} files` : ''}</span>
              </button>
              <div className="tiles">
                {ts.map(t => {
                  const tOn = hlFiles.has(t.f.path);
                  return (
                    <button key={t.f.path} className={`tile h${t.heat}${t.heat >= 4 ? ' hot' : ''}${hlFiles.size && !tOn ? ' dim' : ''}${tOn ? ' on' : ''}${selFile === t.f.path ? ' sel' : ''}`}
                      style={{ left: t.x, top: t.y, width: t.w, height: t.h, background: `var(--heat-${t.heat})` }}
                      onClick={() => go.map({ file: t.f.path })}
                      {...cardProps({
                        title: base(t.f.path), tone: t.heat >= 4 ? 'risk' : undefined,
                        lines: [t.f.path, `${plural(t.f.lines, 'line')} · changed in ${plural(t.f.commits, 'commit')} · ${plural(t.f.callers_prod, 'caller')}`, RISK_TEXT[t.heat]!],
                        action: 'Click to see its functions',
                      })}
                      aria-label={`${t.f.path}, ${t.heat >= 4 ? 'hotspot' : t.heat >= 3 ? 'elevated risk' : 'low risk'}. Show file details`}>
                      {t.w > 46 && t.h > 15 && <span>{base(t.f.path)}</span>}
                    </button>
                  );
                })}
              </div>
              {hot > 0 && <span className="sr">{hot} hotspot file{hot === 1 ? '' : 's'}</span>}
            </section>
          );
        })}
      </div>
    </>
  );
}

/** What the map is, in two sentences, and how to read it, above the picture where people look first. */
function MapCaption({ model, narrow }: { model: Model; narrow: boolean }) {
  const name = model.overview?.repo.name;
  const hasLoop = model.arch.modules.some(m => m.in_cycle) || model.arch.edges.some(e => e.kind !== 'down');
  return (
    <header className="caption">
      <h1>How {name ? <span className="mono">{name}</span> : 'this codebase'} is built</h1>
      <p>
        {plural(model.arch.modules.length, 'module')} in {plural(model.arch.layers.length, 'layer')}. Entry points are at the top, and each row
        only calls the rows below it. Each box is a module made of its files; <b className="t-risk">red files</b> are where a change is most likely to cause trouble.
      </p>
      <div className="key" aria-label="How to read the map">
        <span className="k"><i className="k-mod" aria-hidden="true"><i /><i /><i /></i>module · its files, sized by lines</span>
        <span className="k">change risk <span className="k-ramp" aria-hidden="true">{[0, 1, 2, 3, 4].map(i => <i key={i} className={`hk${i}`} />)}</span>low → high</span>
        {!narrow && <span className="k"><svg width="24" height="10" aria-hidden="true"><path d="M1,5 H19" stroke="var(--edge-2)" strokeWidth="2.5" /><path d="M17,1.5 L23,5 L17,8.5z" fill="var(--edge-2)" /></svg>calls between modules</span>}
        {hasLoop && !narrow && <span className="k"><svg width="24" height="10" aria-hidden="true"><path d="M1,5 H22" stroke="var(--risk)" strokeWidth="2" strokeDasharray="4 3" /></svg>loop or upward call</span>}
        <span className="k hint"><Icon name="arrow" size={13} />{narrow ? 'Tap a module or file for details, or start with the findings below.' : 'Hover a module to see all its links. Click anything for details, or start with a finding on the right.'}</span>
      </div>
    </header>
  );
}

function Stacked({ model, w, selFile }: { model: Model; w: number; selFile: string | null }) {
  const n = model.arch.layers.length;
  return (
    <div style={{ padding: 16 }}>
      {model.arch.layers.map((layer, i) => (
        <div key={layer.index} style={{ marginBottom: 18 }}>
          <div className="eyebrow" style={{ marginBottom: 8 }}>{layerName(i, n)}</div>
          {model.arch.modules.filter(m => m.layer === layer.index).map(m => {
            const fs = model.files.filter(f => f.module === m.name);
            const ts = tilesFor(fs, w - 32 - 12, 84, model.threshold);
            return (
              <section key={m.name} className={`mod${m.in_cycle ? ' cycle' : ''}`} style={{ position: 'relative', height: 84 + HEAD_H + 6, marginBottom: 8 }} aria-label={`${m.name} module`}>
                <button className="mod-h" onClick={() => go.map({ module: m.name })}>
                  <span className="dot" style={{ background: model.colors.get(m.name) }} aria-hidden="true" /><span>{m.name}</span>
                  {m.in_cycle && <span className="warn">loop</span>}
                  <span className="meta num">{m.files} files · {(m.lines / 1000).toFixed(1)}k lines</span>
                </button>
                <div className="tiles">
                  {ts.map(t => (
                    <button key={t.f.path} className={`tile h${t.heat}${t.heat >= 4 ? ' hot' : ''}${selFile === t.f.path ? ' sel' : ''}`}
                      style={{ left: t.x, top: t.y, width: t.w, height: t.h, background: `var(--heat-${t.heat})` }}
                      onClick={() => go.map({ file: t.f.path })} aria-label={`${t.f.path}. Show file details`}>
                      {t.w > 46 && t.h > 15 && <span>{base(t.f.path)}</span>}
                    </button>
                  ))}
                </div>
              </section>
            );
          })}
        </div>
      ))}
    </div>
  );
}

function Findings({ model, pinned, onPin, onHover }: { model: Model; pinned: string | null; onPin: (id: string | null) => void; onHover: (f: Finding | null) => void }) {
  const ov = model.overview;
  const prodFiles = model.files.filter(f => f.scope === 'prod');
  const hot = prodFiles.filter(f => f.risk >= model.threshold).length;
  const fns = [...model.ix.syms.values()].filter(s => s.scope === 'prod').length;
  return (
    <>
      <div className="sec">
        <div className="eyebrow">{ov?.repo.name ?? 'This codebase'}{ov?.repo.last_indexed ? ` · indexed ${new Date(ov.repo.last_indexed).toLocaleDateString()}` : ''}</div>
        <h2 className="title">Start here</h2>
        <p className="lede">What stands out in this codebase, most important first, worked out from its calls and git history. Click one to show it on the map.</p>
        <div className="stats">
          <div><b>{prodFiles.length}</b><span>files</span></div>
          <div><b>{fns.toLocaleString()}</b><span>functions</span></div>
          <div><b className={hot ? 'hot' : 'ok'}>{hot}</b><span>hotspots</span></div>
        </div>
      </div>
      <div className="sec">
        <div className="findings" onMouseLeave={() => onHover(null)}>
          {model.findings.map(f => (
            <div key={f.id} className="finding" data-sev={f.severity} data-pinned={pinned === f.id || undefined}
              onMouseEnter={() => onHover(f)}>
              <button style={{ display: 'block', width: '100%' }} onClick={() => onPin(pinned === f.id ? null : f.id)}
                onFocus={() => onHover(f)} onBlur={() => onHover(null)} aria-pressed={pinned === f.id}>
                <span className="sr">{f.severity === 'risk' ? 'Risk: ' : f.severity === 'attention' ? 'Worth a look: ' : 'Good: '}</span>
                <span className="f-t">{f.title}</span>
                <span className="f-d">{f.detail}</span>
                <span className="f-act"><Icon name="map" size={13} />{pinned === f.id ? 'Shown on the map · click to clear' : 'Show on the map'}</span>
              </button>
              {f.traces && f.traces.length > 0 && (
                <div className="traces">
                  <span className="f-lead">What would a change to it affect?</span>
                  {f.traces.map(t => (
                    <button key={t.id} className="chip" onClick={() => go.trace(t.id)}
                      {...cardProps({ title: t.label, lines: ['See everything a change to this would affect, and the tests to run'], action: 'Click to open Impact' })}>
                      <Icon name="trace" size={13} />{t.label}
                    </button>
                  ))}
                </div>
              )}
            </div>
          ))}
          {!model.findings.length && <p className="muted">Nothing stands out: no hotspots, cycles or misplaced code were found.</p>}
        </div>
      </div>
    </>
  );
}

function FilePanel({ model, path }: { model: Model; path: string }) {
  const q = useFile(path);
  const f = q.data?.file ?? model.allFiles.find(x => x.path === path);
  const syms = [...(q.data?.symbols ?? [])].sort((a, b) => b.callers_prod - a.callers_prod || a.line_start - b.line_start);
  const h = f ? heat(f, model.threshold) : 0;
  return (
    <>
      <div className="sec">
        <button className="back" onClick={() => go.map()}><Icon name="back" size={14} />Back to findings</button>
        <div className="eyebrow">{f && <span className="dot" style={{ background: model.colors.get(f.module) }} aria-hidden="true" />}{f?.module}/ · {f?.scope === 'test' ? 'test file' : 'file'}</div>
        <h2 className="title mono">{path}</h2>
        {f && (
          <p className="lede">
            Changed in <b>{f.commits} commit{f.commits === 1 ? '' : 's'}</b> and called from <b>{f.callers_prod} place{f.callers_prod === 1 ? '' : 's'}</b> in production code
            {f.callers_test ? <> and {f.callers_test} in tests</> : null}.{' '}
            {h >= 4 ? 'That combination makes it one of the riskiest files to change: edits here are frequent and travel far.'
              : h >= 3 ? 'Its risk is elevated. Check a function’s impact before changing its behaviour.'
              : 'Changes here are comparatively contained.'}
          </p>
        )}
        {f && (
          <div className="stats">
            <div><b>{f.lines.toLocaleString()}</b><span>lines</span></div>
            <div><b className={h >= 4 ? 'hot' : ''}>{f.commits}</b><span>commits</span></div>
            <div><b>{f.callers_prod}</b><span>callers</span></div>
          </div>
        )}
      </div>
      <div className="sec">
        <h2>Functions, most called first<span className="num">{syms.length || ''}</span></h2>
        {q.isLoading ? <div className="skel" style={{ height: 120 }} /> : q.error ? <p className="note">{q.error.message}</p> : (
          <div className="row-list">
            {syms.map(s => (
              <button key={s.id} className="row-btn" onClick={() => go.trace(String(s.id))}>
                <span className="nm mono">{s.qualified_name || s.name}{s.is_dead && <span className="muted"> · unused?</span>}</span>
                <span className="r num">{s.callers_prod} <Icon name="arrow" size={12} /></span>
              </button>
            ))}
            {!syms.length && <p className="note">No functions were indexed in this file.</p>}
          </div>
        )}
        <p className="note">Numbers are production callers. Click a function to see everything a change to it would affect.</p>
      </div>
    </>
  );
}

function ModulePanel({ model, name }: { model: Model; name: string }) {
  const m = model.arch.modules.find(x => x.name === name);
  if (!m) return <div className="sec"><button className="back" onClick={() => go.map()}><Icon name="back" size={14} />Back to findings</button><p className="muted">No module called {name}.</p></div>;
  const usedBy = model.arch.edges.filter(e => e.to === name).sort((a, b) => b.calls - a.calls);
  const uses = model.arch.edges.filter(e => e.from === name).sort((a, b) => b.calls - a.calls);
  const files = model.files.filter(f => f.module === name).sort((a, b) => b.risk - a.risk);
  const layerIdx = model.arch.layers.findIndex(l => l.index === m.layer);
  const List = ({ edges, dir }: { edges: typeof usedBy; dir: 'from' | 'to' }) => (
    <div className="row-list">
      {edges.map(e => (
        <button key={`${e.from}>${e.to}`} className="row-btn" onClick={() => go.map({ module: e[dir] })}>
          <span className="nm"><span className="dot" style={{ background: model.colors.get(e[dir]) }} aria-hidden="true" /> {e[dir]}/{e.kind !== 'down' && <span style={{ color: 'var(--risk)' }}> · {e.kind === 'cycle' ? 'cycle' : 'calls upward'}</span>}</span>
          <span className="r num">{e.calls} calls</span>
        </button>
      ))}
      {!edges.length && <p className="note" style={{ margin: '0 8px' }}>None.</p>}
    </div>
  );
  return (
    <>
      <div className="sec">
        <button className="back" onClick={() => go.map()}><Icon name="back" size={14} />Back to findings</button>
        <div className="eyebrow"><span className="dot" style={{ background: model.colors.get(name) }} aria-hidden="true" />Module · {layerName(layerIdx, model.arch.layers.length)}</div>
        <h2 className="title mono">{name}/</h2>
        <p className="lede">
          {usedBy.length ? <>Used by <b>{usedBy.length} module{usedBy.length === 1 ? '' : 's'}</b></> : <>Nothing else calls into it</>}
          {uses.length ? <>; depends on <b>{uses.length}</b>.</> : <> and it depends on nothing else.</>}
          {m.in_cycle ? ' It is part of a dependency cycle, so it can’t be changed or tested on its own.' : ''}
        </p>
        <div className="stats">
          <div><b>{m.files}</b><span>files</span></div>
          <div><b>{m.lines.toLocaleString()}</b><span>lines</span></div>
          <div><b>{m.calls_in}</b><span>calls in</span></div>
        </div>
      </div>
      <div className="sec"><h2>Used by</h2><List edges={usedBy} dir="from" /></div>
      <div className="sec"><h2>Depends on</h2><List edges={uses} dir="to" /></div>
      <div className="sec">
        <h2>Files, riskiest first<span className="num">{files.length}</span></h2>
        <div className="row-list">
          {files.map(f => (
            <button key={f.path} className="row-btn" onClick={() => go.map({ file: f.path })}>
              <span className="nm mono"><i className="dot" style={{ background: `var(--heat-${heat(f, model.threshold)})`, borderRadius: 2 }} aria-hidden="true" /> {f.path.split('/').slice(-2).join('/')}</span>
              <span className="r num">{f.commits} commits</span>
            </button>
          ))}
        </div>
      </div>
    </>
  );
}
