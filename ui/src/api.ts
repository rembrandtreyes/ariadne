// Typed client for the dashboard API (shapes: docs/superpowers/specs/2026-11-30-dashboard-v3-api.md).
// Next step for robustness: generate these types from the Rust structs (ts-rs) so drift fails the build.
import { useQuery } from '@tanstack/react-query';

export type Scope = 'prod' | 'test' | 'fixture';
export type ScopeParam = 'prod' | 'all';

export interface FileMetrics {
  path: string; absolute_path: string; module: string; scope: Scope; language: string;
  lines: number; symbols: number; dead: number; commits: number;
  callers_prod: number; callers_test: number; risk: number;
}
export interface FilesResponse { files: FileMetrics[]; max: { commits: number; callers_prod: number }; threshold: number }

export interface ArchModule {
  name: string; layer: number; in_cycle: boolean; cycle_id: number | null; files: number; symbols: number;
  lines: number; commits: number; dead: number; calls_in: number; calls_out: number; calls_in_test: number;
}
export type EdgeKind = 'down' | 'up' | 'cycle';
export interface ArchEdge { from: string; to: string; calls: number; kind: EdgeKind }
export interface Architecture {
  layers: { index: number; name: string }[];
  modules: ArchModule[];
  edges: ArchEdge[];
  test_edges: { to: string; calls: number }[];
}

export interface GraphNode {
  id: string; name: string; qualified_name: string; kind: string; file: string; group: number;
  in_degree: number; out_degree: number; is_dead: boolean; line_start: number; line_end: number; signature: string;
  /** Per symbol: a test inside a production file is 'test', a production function in a test-heavy file is 'prod'. */
  scope: Scope;
}
export interface GraphData { nodes: GraphNode[]; edges: { source: string; target: string; confidence: number }[] }

export interface Overview {
  repo: { name: string | null; last_indexed: string | null; has_git: boolean; commits: number; first_commit: string | null; last_commit: string | null };
  stats: { files: number; symbols: number; calls: number; resolved_calls: number; resolution_rate: number; test_caller_share: number };
  hotspot_count: number;
  threshold: number;
  module_cycles: string[][];
  dead: { prod: number; test: number; fixture: number };
}

export interface SymbolDetail {
  symbol: { id: number; name: string; qualified_name: string; kind: string; file: string; absolute_path: string; line_start: number; line_end: number; signature: string; module: string; scope: Scope; is_dead: boolean };
  description: string;
  metrics: { callers_prod: number; callers_test: number; callees: number; commits: number | null; authors: number | null };
  blast: { total: number; prod: number; max_depth: number; by_depth: { depth: number; total: number; prod: number }[] };
}

export class ApiError extends Error {
  constructor(public status: number, message: string) { super(message); }
}

async function get<T>(path: string, signal?: AbortSignal): Promise<T> {
  let res: Response;
  try {
    res = await fetch(path, { signal, headers: { Accept: 'application/json' } });
  } catch (e) {
    if ((e as Error).name === 'AbortError') throw e;
    throw new ApiError(0, 'Could not reach the dashboard server. Is `ariadne dash` running?');
  }
  if (!res.ok) {
    let msg = `Request failed (${res.status}).`;
    try { const b = (await res.json()) as { message?: string }; if (b.message) msg = b.message; } catch { /* keep default */ }
    throw new ApiError(res.status, msg);
  }
  return (await res.json()) as T;
}

function useApiQuery<T>(key: unknown[], path: string | null) {
  return useQuery<T, ApiError>({ queryKey: key, queryFn: ({ signal }) => get<T>(path as string, signal), enabled: !!path, staleTime: 60_000 });
}

export const useFiles = (scope: ScopeParam) => useApiQuery<FilesResponse>(['files', scope], `/api/files?scope=${scope}`);
export const useArchitecture = (scope: ScopeParam) => useApiQuery<Architecture>(['architecture', scope], `/api/architecture?scope=${scope}`);
export const useGraph = () => useApiQuery<GraphData>(['graph'], '/api/graph');
export const useOverview = (scope: ScopeParam) => useApiQuery<Overview>(['overview', scope], `/api/overview?scope=${scope}`);
export const useSymbol = (id: string | null) => useApiQuery<SymbolDetail>(['symbol', id], id ? `/api/symbol?id=${encodeURIComponent(id)}` : null);

export interface FileDetail {
  file: FileMetrics;
  symbols: { id: number; name: string; qualified_name: string; kind: string; line_start: number; line_end: number; callers_prod: number; callers_test: number; is_dead: boolean }[];
}
export interface EditPlan {
  total_dependents: number;
  edit_order: { step: number; symbol_id: number; name: string; qualified_name: string; kind: string; file: string; depth: number; is_test: boolean }[];
  affected_tests: { name: string; qualified_name: string; file: string }[];
  affected_test_count: number;
  cycle_detected: boolean;
}
export interface Source { code: string; line_start: number; line_end: number; language: string; file: string }
export interface SearchHit { id: string; name: string; qualified_name?: string; kind: string; file: string; line_start: number; callers_prod?: number }

export const useFile = (path: string | null) => useApiQuery<FileDetail>(['file', path], path ? `/api/file?path=${encodeURIComponent(path)}` : null);
export const usePlan = (id: string | null) => useApiQuery<EditPlan>(['plan', id], id ? `/api/propose_edit_plan?id=${encodeURIComponent(id)}` : null);
export const useSource = (id: string | null) => useApiQuery<Source>(['source', id], id ? `/api/source?id=${encodeURIComponent(id)}&context=0` : null);
export function searchSymbols(q: string, signal?: AbortSignal) {
  return get<SearchHit[]>(`/api/search?q=${encodeURIComponent(q)}&limit=12`, signal);
}
