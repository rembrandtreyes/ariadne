// Architecture: modules in the dependency layers Ariadne computes (top = entry points), edges routed through
// the gaps between boxes, weight = number of calls. Select a module to trace what it uses and what uses it.
import { memo, useEffect, useMemo, useState } from 'react';
import { ReactFlow, useReactFlow, Background, BackgroundVariant, Controls, Handle, Position, BaseEdge, EdgeLabelRenderer, type Node, type Edge, type NodeProps, type EdgeProps } from '@xyflow/react';
import { useArchitecture, useFiles, type ArchModule, type EdgeKind, type FileMetrics } from '../api';
import { usePrefs } from '../lib/app-state';
import { modulePalette, riskColor } from '../lib/palette';
import { layeredLayout } from '../lib/layered';
import { Icon } from '../components/icons';

type ModData = { m: ArchModule; color: string; cells: { w: number; c: string; title: string }[]; state: 'sel' | 'faded' | 'normal' } & Record<string, unknown>;
type BandData = { label: string } & Record<string, unknown>;
type EdgeData = { d: string; label: { x: number; y: number }; kind: EdgeKind; calls: number; state: 'in' | 'out' | 'faded' | 'normal'; weak: boolean } & Record<string, unknown>;

const NODE_H = 92;

const ModuleNode = memo(function ModuleNode({ data }: NodeProps<Node<ModData, 'module'>>) {
  const { m, color, cells, state } = data;
  return (
    <div className={`mod ${state === 'sel' ? 'sel' : state === 'faded' ? 'faded' : ''}`} style={{ borderTop: `3px solid ${color}` }}>
      <Handle type="target" position={Position.Top} style={{ opacity: 0 }} />
      <div className="top"><span className="nm">{m.name}/</span>{m.in_cycle && <span className="cyc">cycle</span>}</div>
      <div className="meta num">{m.symbols} symbols · {m.lines >= 1000 ? `${(m.lines / 1000).toFixed(1)}k` : m.lines} lines · {m.commits} commits</div>
      <div className="cells" aria-hidden="true">{cells.map((c, i) => <i key={i} title={c.title} style={{ flex: c.w, background: c.c }} />)}</div>
      <Handle type="source" position={Position.Bottom} style={{ opacity: 0 }} />
    </div>
  );
});

function BandNode({ data }: NodeProps<Node<BandData, 'band'>>) {
  return <div className="band"><span className="band-label">{data.label}</span></div>;
}

function RoutedEdge({ id, data }: EdgeProps<Edge<EdgeData, 'routed'>>) {
  if (!data) return null;
  const { d, label, kind, calls, state, weak } = data;
  if (weak && state !== 'in' && state !== 'out') return null;
  const color = state === 'in' ? 'var(--thread)' : kind === 'cycle' ? 'var(--red)' : kind === 'up' ? 'var(--amber)' : state === 'out' ? 'var(--ink-2)' : 'var(--line-2)';
  const width = 1.2 + Math.log2(Math.max(1, calls)) * 0.9;
  return (
    <>
      <BaseEdge id={id} path={d} style={{
        stroke: color, strokeWidth: width, opacity: state === 'faded' ? 0.1 : 1,
        strokeDasharray: kind === 'cycle' ? '6 5' : kind === 'up' ? '2 4' : undefined,
        animation: kind === 'cycle' ? 'dash 1.2s linear infinite' : undefined,
      }} />
      {(state === 'in' || state === 'out') && (
        <EdgeLabelRenderer>
          <div className="elabel" style={{ transform: `translate(-50%, -50%) translate(${label.x}px, ${label.y}px)` }}>{calls}</div>
        </EdgeLabelRenderer>
      )}
    </>
  );
}

/** Re-fit smoothly when the inspector opens or closes, so it never hides part of the map. */
function FitOnResize({ dep }: { dep: boolean }) {
  const { fitView } = useReactFlow();
  useEffect(() => { const t = window.setTimeout(() => { void fitView({ padding: 0.06, duration: 450 }); }, 30); return () => clearTimeout(t); }, [dep, fitView]);
  return null;
}

const nodeTypes = { module: ModuleNode, band: BandNode };
const edgeTypes = { routed: RoutedEdge };

export default function Architecture() {
  const { scope, theme } = usePrefs();
  const dark = theme === 'dark';
  const archQ = useArchitecture(scope);
  const filesQ = useFiles('prod');
  const [sel, setSel] = useState<string | null>(null);
  const lay = useMemo(() => {
    if (!archQ.data || !filesQ.data) return null;
    const a = archQ.data;
    const colors = modulePalette(a.modules.map(m => ({ name: m.name, size: m.symbols })), dark);
    const byMod = new Map<string, FileMetrics[]>();
    for (const f of filesQ.data.files) { const l = byMod.get(f.module) ?? []; l.push(f); byMod.set(f.module, l); }
    const L = layeredLayout(a, 1500, 160, NODE_H);
    const bands = L.rows.map(r => ({
      id: `band-${r.index}`, type: 'band', position: { x: 0, y: r.y + 6 }, data: { label: `${r.name} · L${r.index}` },
      draggable: false, selectable: false, focusable: false, zIndex: -1, style: { width: L.width, height: r.h - 12 },
    }) as Node<BandData, 'band'>);
    return { L, colors, byMod, bands };
  }, [archQ.data, filesQ.data, dark]);
  const error: string | null = null;

  const arch = archQ.data;
  const related = useMemo(() => {
    const s = new Set<string>();
    if (sel && arch) for (const e of arch.edges) { if (e.from === sel) s.add(e.to); if (e.to === sel) s.add(e.from); }
    return s;
  }, [sel, arch]);

  const nodes = useMemo<Node[]>(() => {
    if (!lay || !arch) return [];
    const mods = arch.modules.map<Node<ModData, 'module'>>(m => {
      const p = lay.L.boxes.get(m.name);
      const fs = (lay.byMod.get(m.name) ?? []).slice().sort((a, b) => b.lines - a.lines);
      return {
        id: m.name, type: 'module', position: { x: p?.x ?? 0, y: p?.y ?? 0 }, draggable: false,
        style: { width: p?.w, height: NODE_H },
        data: { m, color: lay.colors.get(m.name) ?? '#888', state: sel === m.name ? 'sel' : sel && !related.has(m.name) ? 'faded' : 'normal',
          cells: fs.map(f => ({ w: Math.max(1, f.lines), c: riskColor(f.risk, dark), title: `${f.path}: risk ${f.risk.toFixed(2)}` })) },
      };
    });
    return [...lay.bands, ...mods];
  }, [lay, arch, sel, related, dark]);

  const edges = useMemo<Edge[]>(() => {
    if (!lay || !arch) return [];
    return lay.L.edges.map<Edge<EdgeData, 'routed'>>(e => {
      const id = `${e.from}>${e.to}`;
      const state = !sel ? 'normal' : e.to === sel ? 'in' : e.from === sel ? 'out' : 'faded';
      return { id, source: e.from, target: e.to, type: 'routed', zIndex: state === 'in' || state === 'out' ? 2 : 0, data: { d: e.d, label: e.label, kind: e.kind, calls: e.calls, state, weak: e.calls < 2 } };
    });
  }, [lay, arch, sel]);

  const m = sel && arch ? arch.modules.find(x => x.name === sel) : null;
  const uses = sel && arch ? arch.edges.filter(e => e.from === sel).sort((a, b) => b.calls - a.calls) : [];
  const usedBy = sel && arch ? arch.edges.filter(e => e.to === sel).sort((a, b) => b.calls - a.calls) : [];
  const maxCalls = Math.max(1, ...uses.map(e => e.calls), ...usedBy.map(e => e.calls));
  const cycles = arch ? new Set(arch.modules.filter(x => x.in_cycle).map(x => x.cycle_id)).size : 0;
  const err = error ?? archQ.error?.message ?? filesQ.error?.message;

  return (
    <div className="view">
      {err && <div className="error"><div><b>The map could not load</b>{err}</div></div>}
      {!err && !lay && <div className="loading">Loading modules…</div>}
      {lay && (
        <div className="flowwrap" style={{ right: m ? 380 : 0 }}><ReactFlow nodes={nodes} edges={edges} nodeTypes={nodeTypes} edgeTypes={edgeTypes} fitView fitViewOptions={{ padding: 0.06 }}
          minZoom={0.2} maxZoom={2} nodesDraggable={false} nodesConnectable={false} elementsSelectable
          onNodeClick={(_, n) => { if (n.type === 'module') setSel(s => (s === n.id ? null : n.id)); }}
          onPaneClick={() => setSel(null)} proOptions={{ hideAttribution: true }} colorMode={dark ? 'dark' : 'light'}>
          <FitOnResize dep={!!m} />
          <Background variant={BackgroundVariant.Dots} gap={22} size={1.2} color={dark ? '#1c2130' : '#d5d9e2'} />
          <Controls showInteractive={false} position="bottom-left" />
        </ReactFlow></div>
      )}
      <div className="hud">
        <h1>How the modules depend on each other</h1>
        <p>Rows are layers: modules call down into the rows beneath. Line weight is calls; dashed red is a cycle. Click a module to trace it.</p>
        {arch && <span className="pill num">{arch.modules.length} modules · {arch.layers.length} layers · {cycles} {cycles === 1 ? 'cycle' : 'cycles'}</span>}
      </div>
      {m && (
        <aside className="panel" aria-label={`Module ${m.name}`}>
          <button className="close" aria-label="Close" onClick={() => setSel(null)}><Icon name="close" /></button>
          <header>
            <div className="k"><i className="dot" style={{ background: lay?.colors.get(m.name) }} /><span>{arch?.layers.find(l => l.index === m.layer)?.name}{m.in_cycle ? ' · in a cycle' : ''}</span></div>
            <h2>{m.name}/</h2>
          </header>
          <div className="body">
            <div className="stats">
              <div><b>{m.symbols}</b><span>symbols</span></div><div><b>{m.files}</b><span>files</span></div><div><b>{m.commits}</b><span>commits</span></div>
            </div>
            <EdgeList title="Uses" items={uses.map(e => ({ name: e.to, calls: e.calls, kind: e.kind }))} max={maxCalls} color={'var(--ink-2)'} onPick={setSel} />
            <EdgeList title="Used by" items={usedBy.map(e => ({ name: e.from, calls: e.calls, kind: e.kind }))} max={maxCalls} color={'var(--thread)'} onPick={setSel} />
          </div>
        </aside>
      )}
    </div>
  );
}

function EdgeList({ title, items, max, color, onPick }: { title: string; items: { name: string; calls: number; kind: EdgeKind }[]; max: number; color: string; onPick: (n: string) => void }) {
  return (
    <div>
      <div className="dim" style={{ fontSize: 12.5, marginBottom: 6 }}>{title}</div>
      {items.length === 0 && <div className="dim" style={{ fontSize: 13 }}>Nothing</div>}
      <div className="hops">
        {items.map(i => (
          <button key={i.name} className="hop" style={{ textAlign: 'left' }} onClick={() => onPick(i.name)}>
            <span className="mono" style={{ overflow: 'hidden', textOverflow: 'ellipsis', color: i.kind === 'cycle' ? 'var(--red)' : undefined }}>{i.name}/</span>
            <span className="bar"><i style={{ width: `${(i.calls / max) * 100}%`, background: i.kind === 'cycle' ? 'var(--red)' : color }} /></span>
            <span className="num">{i.calls}</span>
          </button>
        ))}
      </div>
    </div>
  );
}
