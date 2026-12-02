// One hook that loads everything the views share and derives the graph index, module colours and findings
// once. Queries are cached by TanStack Query, so switching views never refetches.
import { useMemo } from 'react';
import { useArchitecture, useFiles, useGraph, useOverview, type ApiError } from '../api';
import { computeFindings, type Finding } from './findings';
import { buildIndex, type GraphIndex } from './graph';
import { modulePalette } from './palette';
import { usePrefs } from './app-state';
import type { Architecture, FileMetrics, Overview } from '../api';

export interface Model {
  arch: Architecture; files: FileMetrics[]; allFiles: FileMetrics[]; threshold: number;
  overview: Overview | undefined; ix: GraphIndex; colors: Map<string, string>; findings: Finding[];
}

export function useModel(): { model: Model | null; error: ApiError | null; loading: boolean } {
  const { scope, theme } = usePrefs();
  const graph = useGraph();
  const all = useFiles('all');
  const files = useFiles(scope);
  const arch = useArchitecture(scope);
  const overview = useOverview(scope);
  const error = graph.error ?? all.error ?? files.error ?? arch.error ?? null;

  const ix = useMemo(() => (graph.data && all.data ? buildIndex(graph.data, all.data.files) : null), [graph.data, all.data]);
  const colors = useMemo(
    () => (arch.data ? modulePalette(arch.data.modules.map(m => ({ name: m.name, size: m.symbols })), theme === 'dark') : new Map<string, string>()),
    [arch.data, theme],
  );
  const findings = useMemo(
    () => (arch.data && files.data && ix ? computeFindings(arch.data, files.data.files, ix, files.data.threshold) : []),
    [arch.data, files.data, ix],
  );
  const model = arch.data && files.data && all.data && ix
    ? { arch: arch.data, files: files.data.files, allFiles: all.data.files, threshold: files.data.threshold, overview: overview.data, ix, colors, findings }
    : null;
  return { model, error, loading: !model && !error };
}
