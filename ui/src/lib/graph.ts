// In-memory index over /api/graph: who calls whom, with every symbol classified as production or test
// (by the server, per symbol). Both views read from here, so "callers", "impact" and "tests" mean the same
// thing everywhere.
import type { FileMetrics, GraphData, Scope } from '../api';

export interface Sym { id: string; name: string; qn: string; kind: string; file: string; module: string; scope: Scope; line: number }
export interface GraphIndex {
  syms: Map<string, Sym>;
  callers: Map<string, Set<string>>; // id -> ids that call it
  callees: Map<string, Set<string>>; // id -> ids it calls
  prodEdges: number;
}

export function buildIndex(graph: GraphData, files: FileMetrics[]): GraphIndex {
  const byPath = new Map(files.map(f => [f.path, f]));
  const syms = new Map<string, Sym>();
  for (const n of graph.nodes) {
    const f = byPath.get(n.file);
    const scope = n.scope ?? f?.scope;
    if (!f || scope === 'fixture') continue;
    if (n.name.startsWith('<')) {
      // Top-level code. In a test file it is the test (JS/TS describe/it blocks), so keep it, named by file;
      // in production it is noise in the picture.
      if (scope !== 'test') continue;
      const base = n.file.split('/').pop() ?? n.file;
      syms.set(n.id, { id: n.id, name: base, qn: n.file, kind: 'module', file: n.file, module: f.module, scope, line: n.line_start });
      continue;
    }
    syms.set(n.id, { id: n.id, name: n.name, qn: n.qualified_name || n.name, kind: n.kind, file: n.file, module: f.module, scope, line: n.line_start });
  }
  const callers = new Map<string, Set<string>>(), callees = new Map<string, Set<string>>();
  let prodEdges = 0;
  for (const e of graph.edges) {
    if (e.source === e.target || !syms.has(e.source) || !syms.has(e.target)) continue;
    const out = callees.get(e.source) ?? new Set<string>();
    if (out.has(e.target)) continue;
    out.add(e.target); callees.set(e.source, out);
    const inn = callers.get(e.target) ?? new Set<string>();
    inn.add(e.source); callers.set(e.target, inn);
    if (syms.get(e.source)?.scope === 'prod' && syms.get(e.target)?.scope === 'prod') prodEdges += 1;
  }
  return { syms, callers, callees, prodEdges };
}

export interface Hop { prod: string[]; tests: string[] }
export interface Impact { up: Hop[]; down: Hop[]; parent: Map<string, string> }

/** Breadth-first rings around a symbol: `up` = callers by hop (what a change affects), `down` = callees by hop
 *  (what it depends on). Each symbol appears once, at its nearest hop. `parent` links each symbol to the
 *  symbol one hop closer to the focus, which is the thread drawn on hover. */
export function impactOf(ix: GraphIndex, focus: string, upHops = 3, downHops = 2): Impact {
  const parent = new Map<string, string>();
  const walk = (adj: Map<string, Set<string>>, hops: number): Hop[] => {
    const seen = new Set([focus]);
    let frontier = [focus];
    const out: Hop[] = [];
    for (let d = 1; d <= hops && frontier.length; d++) {
      const next: string[] = [];
      for (const n of frontier) {
        for (const m of adj.get(n) ?? []) {
          if (seen.has(m)) continue;
          seen.add(m); next.push(m); parent.set(m, n);
        }
      }
      const prod = next.filter(id => ix.syms.get(id)?.scope === 'prod');
      const tests = next.filter(id => ix.syms.get(id)?.scope === 'test');
      if (!prod.length && !tests.length) break;
      out.push({ prod, tests });
      // Tests are leaves for impact purposes: nothing in production depends on a test.
      frontier = prod;
    }
    return out;
  };
  return { up: walk(ix.callers, upHops), down: walk(ix.callees, downHops), parent };
}

export interface TestHit { id: string; depth: number }

/** Every test that reaches `focus`, at any distance, each at its nearest distance (1 = calls it directly).
 *  Unlike `impactOf`, this walks through test code too: a test that calls a shared test helper which calls
 *  `focus` exercises it. This is the one count of "tests to run" every part of the UI shows. */
export function testsReaching(ix: GraphIndex, focus: string): TestHit[] {
  const seen = new Set([focus]);
  const out: TestHit[] = [];
  let frontier = [focus];
  for (let d = 1; frontier.length; d++) {
    const next: string[] = [];
    for (const n of frontier) {
      for (const m of ix.callers.get(n) ?? []) {
        if (seen.has(m)) continue;
        seen.add(m); next.push(m);
        if (ix.syms.get(m)?.scope === 'test') out.push({ id: m, depth: d });
      }
    }
    frontier = next;
  }
  const name = (id: string) => ix.syms.get(id)?.qn ?? '';
  return out.sort((a, b) => a.depth - b.depth || name(a.id).localeCompare(name(b.id)));
}

export function shortName(s: Sym): string {
  const parts = s.qn.split(/::|\./);
  return parts.length > 1 ? parts.slice(-2).join('::') : s.qn;
}
