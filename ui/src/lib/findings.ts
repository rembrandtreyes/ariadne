// Findings: plain sentences computed from the graph, each with the evidence to light up on the map.
// They answer "what stands out?" for a newcomer and are checkable by a reviewer.
import type { Architecture, FileMetrics } from '../api';
import type { GraphIndex } from './graph';

export type Severity = 'risk' | 'attention' | 'good';
export type Highlight = { files?: string[]; modules?: string[]; edges?: [string, string][]; arrows?: { file: string; to: string }[] };
export interface Finding {
  id: string; severity: Severity; title: string; detail: string;
  highlight: Highlight;
  traces?: { id: string; label: string }[];
}

const WORDS = ['No', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine'];
const word = (n: number) => WORDS[n] ?? String(n);
const list = (xs: string[]) => (xs.length <= 1 ? xs.join('') : `${xs.slice(0, -1).join(', ')} and ${xs[xs.length - 1]}`);
const base = (p: string) => p.split('/').slice(-2).join('/');

export function computeFindings(arch: Architecture, files: FileMetrics[], ix: GraphIndex, threshold: number): Finding[] {
  const out: Finding[] = [];
  const prodFiles = files.filter(f => f.scope === 'prod');

  // 1. Change hotspots.
  const hot = prodFiles.filter(f => f.risk >= threshold).sort((a, b) => b.risk - a.risk);
  if (hot.length) {
    const topSym = (path: string) => {
      let best: { id: string; n: number } | null = null;
      for (const s of ix.syms.values()) if (s.file === path) { const n = ix.callers.get(s.id)?.size ?? 0; if (!best || n > best.n) best = { id: s.id, n }; }
      return best?.id;
    };
    out.push({
      id: 'hotspots', severity: 'risk',
      title: `${word(hot.length)} file${hot.length === 1 ? '' : 's'} carry most of the change risk`,
      detail: `${list(hot.slice(0, 3).map(f => base(f.path)))} ${hot.length === 1 ? 'changes' : 'change'} in more commits than almost anything else and ${hot.length === 1 ? 'is' : 'are'} called from across the codebase, so a change there travels furthest.`,
      highlight: { files: hot.map(f => f.path) },
      traces: hot.slice(0, 2).map(f => ({ id: topSym(f.path) ?? '', label: base(f.path) })).filter(t => t.id),
    });
  }

  // 2. Module cycles.
  const cycleIds = [...new Set(arch.modules.filter(m => m.in_cycle).map(m => m.cycle_id))];
  for (const cid of cycleIds) {
    const mods = arch.modules.filter(m => m.cycle_id === cid).map(m => m.name);
    const edges = arch.edges.filter(e => mods.includes(e.from) && mods.includes(e.to));
    const desc = edges.map(e => `${e.calls} from ${e.from}/`).join(', ');
    out.push({
      id: `cycle-${cid}`, severity: 'risk',
      title: `${list(mods.map(m => `${m}/`))} depend on each other`,
      detail: `They call each other (${desc}), so neither can be changed, tested or reused on its own. Moving the shared code down a layer breaks the loop.`,
      highlight: { modules: mods, edges: edges.map(e => [e.from, e.to]) },
    });
  }

  // 3. A shared dependency many modules lean on heavily.
  const heavyIn = new Map<string, { from: string; calls: number }[]>();
  for (const e of arch.edges) if (e.calls >= 20 && e.kind !== 'cycle') heavyIn.set(e.to, [...(heavyIn.get(e.to) ?? []), { from: e.from, calls: e.calls }]);
  const shared = [...heavyIn].sort((a, b) => b[1].length - a[1].length)[0];
  if (shared && shared[1].length >= 2) {
    const [m, deps] = shared;
    deps.sort((a, b) => b.calls - a.calls);
    out.push({
      id: 'shared', severity: 'attention',
      title: `${m}/ is everyone's dependency`,
      detail: `${list(deps.map(d => `${d.from}/`))} each make ${Math.min(...deps.map(d => d.calls))}+ calls into it. A change to its interface lands on all of them at once.`,
      highlight: { modules: [m, ...deps.map(d => d.from)], edges: deps.map(d => [d.from, m]) },
    });
  }

  // 4. Widest reach: the function called from the most modules. Constructors are skipped: unresolved
  //    `Type::new()` calls are matched by bare name, which inflates them (see the resolver note in CHANGELOG).
  let reach: { id: string; mods: Set<string> } | null = null;
  for (const [id, cs] of ix.callers) {
    const s = ix.syms.get(id);
    if (!s || s.scope !== 'prod' || ['new', 'default', 'from', 'clone'].includes(s.name)) continue;
    const mods = new Set([...cs].map(c => ix.syms.get(c)).filter(c => c && c.scope === 'prod' && c.module !== s.module).map(c => c!.module));
    if (!reach || mods.size > reach.mods.size) reach = { id, mods };
  }
  if (reach && reach.mods.size >= 4) {
    const s = ix.syms.get(reach.id)!;
    out.push({
      id: 'reach', severity: 'attention',
      title: `${s.qn} is called from ${reach.mods.size} other modules`,
      detail: `It is the single function whose change reaches the most of the codebase. Check its impact before you touch it.`,
      highlight: { modules: [s.module, ...reach.mods], files: [s.file] },
      traces: [{ id: s.id, label: s.qn }],
    });
  }

  // 5. Functions that probably live in the wrong module.
  const misplaced: { id: string; to: string; n: number; tot: number }[] = [];
  for (const s of ix.syms.values()) {
    if (s.scope !== 'prod' || s.module === 'root' || s.name === 'main') continue;
    const counts = new Map<string, number>();
    for (const o of [...(ix.callers.get(s.id) ?? []), ...(ix.callees.get(s.id) ?? [])]) {
      const os = ix.syms.get(o);
      if (os && os.scope === 'prod') counts.set(os.module, (counts.get(os.module) ?? 0) + 1);
    }
    const tot = [...counts.values()].reduce((a, b) => a + b, 0);
    if (tot < 4) continue;
    const [to, n] = [...counts].filter(([m]) => m !== s.module).sort((a, b) => b[1] - a[1])[0] ?? ['', 0];
    if (to && n / tot >= 0.7 && (counts.get(s.module) ?? 0) / tot <= 0.2) misplaced.push({ id: s.id, to, n, tot });
  }
  if (misplaced.length) {
    misplaced.sort((a, b) => b.n - a.n);
    const first = ix.syms.get(misplaced[0]!.id)!;
    out.push({
      id: 'misplaced', severity: 'attention',
      title: `${word(misplaced.length)} function${misplaced.length === 1 ? '' : 's'} may be in the wrong module`,
      detail: `${first.qn} lives in ${first.module}/ but ${misplaced[0]!.n} of its ${misplaced[0]!.tot} links are with ${misplaced[0]!.to}/. Code that mostly talks to another module usually belongs there.`,
      highlight: { files: misplaced.map(m => ix.syms.get(m.id)!.file), arrows: misplaced.map(m => ({ file: ix.syms.get(m.id)!.file, to: m.to })) },
      traces: misplaced.slice(0, 4).map(m => ({ id: m.id, label: ix.syms.get(m.id)!.qn })),
    });
  }

  // 6. Self-contained modules: good news, and where changes are safest.
  const outCalls = new Map<string, Map<string, number>>();
  for (const [a, bs] of ix.callees) {
    const sa = ix.syms.get(a);
    if (!sa || sa.scope !== 'prod') continue;
    for (const b of bs) {
      const sb = ix.syms.get(b);
      if (!sb || sb.scope !== 'prod') continue;
      const m = outCalls.get(sa.module) ?? new Map<string, number>();
      m.set(sb.module, (m.get(sb.module) ?? 0) + 1); outCalls.set(sa.module, m);
    }
  }
  const cohesive = [...outCalls].map(([m, c]) => { const tot = [...c.values()].reduce((a, b) => a + b, 0); return { m, tot, inside: (c.get(m) ?? 0) / Math.max(1, tot) }; })
    .filter(x => x.tot >= 20 && x.inside >= 0.85).sort((a, b) => b.inside - a.inside);
  if (cohesive.length) {
    out.push({
      id: 'cohesive', severity: 'good',
      title: `${list(cohesive.map(c => `${c.m}/`))} ${cohesive.length === 1 ? 'is' : 'are'} self-contained`,
      detail: `${list(cohesive.map(c => `${Math.round(c.inside * 100)}%`))} of their calls stay inside. These are the safest places to change in isolation.`,
      highlight: { modules: cohesive.map(c => c.m) },
    });
  }

  const order: Record<Severity, number> = { risk: 0, attention: 1, good: 2 };
  return out.sort((a, b) => order[a.severity] - order[b.severity]);
}
