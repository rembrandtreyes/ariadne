// Hotspots: every production file as a tile. Area = lines of code, colour = change risk (how often it
// changes × how much production code calls into it). The big warm tiles are where to look first.
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { hierarchy, treemap, treemapSquarify, type HierarchyRectangularNode } from 'd3-hierarchy';
import { scaleSequential } from 'd3-scale';
import { useFiles, type FileMetrics } from '../api';
import { usePrefs } from '../lib/app-state';
import { riskColor } from '../lib/palette';

type Leaf = { name: string; file?: FileMetrics; children?: Leaf[] };
type Mode = 'risk' | 'commits' | 'callers';

function useSize<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return undefined;
    const ro = new ResizeObserver(([e]) => { if (e) setSize({ w: e.contentRect.width, h: e.contentRect.height }); });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, size] as const;
}

export default function Hotspots() {
  const { theme } = usePrefs();
  const dark = theme === 'dark';
  const { data, error } = useFiles('prod');
  const [ref, { w, h }] = useSize<HTMLDivElement>();
  const [hover, setHover] = useState<{ f: FileMetrics; x: number; y: number } | null>(null);
  const [mode, setMode] = useState<Mode>('risk');

  const root = useMemo(() => {
    if (!data || w < 50 || h < 50) return null;
    const byMod = new Map<string, FileMetrics[]>();
    for (const f of data.files) if (f.lines > 0) { const l = byMod.get(f.module) ?? []; l.push(f); byMod.set(f.module, l); }
    const tree: Leaf = { name: 'root', children: [...byMod].map(([name, fs]) => ({ name, children: fs.map(f => ({ name: f.path, file: f })) })) };
    const hRoot = hierarchy<Leaf>(tree).sum(d => d.file?.lines ?? 0).sort((a, b) => (b.value ?? 0) - (a.value ?? 0));
    return treemap<Leaf>().tile(treemapSquarify.ratio(1.3)).size([w, h]).paddingOuter(3).paddingTop(24).paddingInner(2).round(true)(hRoot);
  }, [data, w, h]);

  const color = useMemo(() => {
    if (!data) return (_: FileMetrics) => '#888';
    if (mode === 'risk') return (f: FileMetrics) => riskColor(f.risk, dark);
    const max = Math.max(1, ...data.files.map(f => (mode === 'commits' ? f.commits : f.callers_prod)));
    const s = scaleSequential<string>([0, Math.sqrt(max)], t => (dark ? `rgba(143,152,255,${0.08 + 0.92 * t})` : `rgba(52,67,217,${0.06 + 0.9 * t})`));
    return (f: FileMetrics) => s(Math.sqrt(mode === 'commits' ? f.commits : f.callers_prod));
  }, [data, mode, dark]);

  const hot = data ? data.files.filter(f => f.risk >= data.threshold).sort((a, b) => b.risk - a.risk) : [];
  const words = ['No files', 'One file', 'Two files', 'Three files', 'Four files'];
  const leaves = root ? (root.leaves() as HierarchyRectangularNode<Leaf>[]) : [];
  const groups = root ? ((root.children ?? []) as HierarchyRectangularNode<Leaf>[]) : [];

  return (
    <div className="view">
      <div className="hud">
        <h1>{data ? `${words[hot.length] ?? `${hot.length} files`} carry most of the change risk` : 'Where change risk concentrates'}</h1>
        <p>Each tile is a file; area is its size. {mode === 'risk' ? 'Warm tiles change often and are called widely, so a change there travels furthest.' : mode === 'commits' ? 'Brighter tiles changed in more commits.' : 'Brighter tiles have more production callers.'}</p>
        <div className="seg" role="group" aria-label="Colour tiles by" style={{ display: 'inline-flex', marginTop: 10, pointerEvents: 'auto' }}>
          {(['risk', 'commits', 'callers'] as Mode[]).map(k => <button key={k} aria-pressed={mode === k} onClick={() => setMode(k)}>{k === 'risk' ? 'Risk' : k === 'commits' ? 'Commits' : 'Callers'}</button>)}
        </div>
      </div>
      {error && <div className="error"><div><b>Files could not load</b>{error.message}</div></div>}
      <div className={`tm${hover ? ' has-hover' : ''}`} ref={ref} onMouseLeave={() => setHover(null)}>
        {root && (
          <svg role="img" aria-label={`Treemap of ${leaves.length} files by size, coloured by ${mode}`}>
            {groups.map(g => (
              <g key={g.data.name}>
                <rect x={g.x0} y={g.y0} width={g.x1 - g.x0} height={g.y1 - g.y0} rx={8} fill="none" stroke="var(--line-2)" />
                {g.x1 - g.x0 > 60 && <text className="mod-l" x={g.x0 + 8} y={g.y0 + 16}>{g.data.name}/</text>}
              </g>
            ))}
            {leaves.map(l => {
              const f = l.data.file as FileMetrics;
              const lw = l.x1 - l.x0, lh = l.y1 - l.y0;
              const label = f.path.split('/').pop() ?? f.path;
              const show = lw > 74 && lh > 30;
              return (
                <g key={f.path}>
                  <rect className={`file${hover?.f.path === f.path ? ' on' : ''}`} x={l.x0} y={l.y0} width={lw} height={lh} rx={4} fill={color(f)}
                    onMouseMove={e => setHover({ f, x: e.clientX, y: e.clientY })} />
                  {show && <text className={lw > 140 && lh > 46 ? 'big' : ''} x={l.x0 + 8} y={l.y0 + 18}>{label.length * 7 > lw - 12 ? `${label.slice(0, Math.max(3, Math.floor((lw - 20) / 7)))}…` : label}</text>}
                  {show && lh > 46 && <text x={l.x0 + 8} y={l.y0 + 36} style={{ fill: 'var(--ink-2)' }}>{mode === 'risk' ? `risk ${f.risk.toFixed(2)}` : mode === 'commits' ? `${f.commits} commits` : `${f.callers_prod} callers`}</text>}
                </g>
              );
            })}
          </svg>
        )}
      </div>
      {hover && (
        <div className="tip" style={{ left: Math.min(hover.x + 14, window.innerWidth - 330), top: hover.y + 14 }}>
          <b>{hover.f.path}</b>
          <span className="num">risk {hover.f.risk.toFixed(2)} · {hover.f.commits} commits · {hover.f.callers_prod} production callers</span><br />
          <span className="num dim">{hover.f.lines.toLocaleString()} lines · {hover.f.symbols} symbols{hover.f.dead ? ` · ${hover.f.dead} unreachable` : ''}</span>
        </div>
      )}
    </div>
  );
}
