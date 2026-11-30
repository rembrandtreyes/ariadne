// Health: every finding, as tables you can sort and filter. Each tab says what it is and why it matters.
import { html, useEffect, useMemo } from '../lib.js';
import { useApi } from '../api.js';
import { useStore } from '../store.js';
import { href } from '../router.js';
import { noteKnot } from '../thread.js';
import { fmt } from '../format.js';
import { Term, Explain, DataSource, Loading, ErrorState, PathText } from '../components/ui.js';
import { DataTable } from '../components/table.js';

const TABS = [
  { id: 'hotspots', label: 'Hotspots', term: 'hotspot', endpoint: '/api/complexity_hotspots', tool: 'get_complexity_hotspots',
    explain: 'Functions with the most callers, with how often their code changed. Start reviews and refactoring here.' },
  { id: 'gods', label: 'God objects', term: 'god', endpoint: '/api/god_objects', tool: 'get_god_objects',
    explain: 'Symbols a very large part of the code depends on. Changing one is expensive; consider narrowing what callers need from it.' },
  { id: 'cycles', label: 'Cycles', term: 'cycle', endpoint: '/api/graph/insights', tool: 'detect_cycles',
    explain: 'Functions that call each other in a loop. Usually intended recursion; worth a look when they span files.' },
  { id: 'unreachable', label: 'Unreachable', term: 'unreachable', endpoint: '/api/overview', tool: 'find_dead_code',
    explain: 'Code nothing calls. Often safe to delete once you have checked for dynamic use (callbacks, reflection, public API).' },
  { id: 'cochange', label: 'Co-change', term: 'cochange', endpoint: '/api/coupling?limit=80', tool: 'get_coupling',
    explain: 'Files that keep changing in the same commits. A strong pair with no calls between them can hide a shared format or duplicated logic.' },
];

export function HealthView({ route }) {
  const tab = TABS.find(t => t.id === route.segs[1]) || TABS[0];
  const scope = useStore(s => s.prefs.scope);
  const files = useApi('/api/files', { scope: 'all' });
  const scopeOf = useMemo(() => {
    const m = new Map((files.data ? files.data.files : []).map(f => [f.path, f.scope]));
    return p => m.get(p) || (/(^|\/)(fixtures|testdata|__fixtures__)\//.test(p) ? 'fixture' : /^(tests?|spec|__tests__)\//.test(p) ? 'test' : 'prod');
  }, [files.data]);
  const keep = p => { const s = scopeOf(p); return s === 'prod' || (scope === 'all' && s === 'test'); };
  useEffect(() => { noteKnot(route.raw, { label: `health · ${tab.label.toLowerCase()}`, facts: '' }); }, [tab.id]);

  return html`<div class="page">
    <h1 class="page-h">Health</h1>
    <p class="lede">Every finding Ariadne computes, as tables you can sort and filter. ${scope === 'all' ? 'Test code is included.' : 'Test code is excluded; switch to With tests to include it.'} Test fixtures are always left out.</p>
    <div class="tabs" role="tablist" aria-label="Findings">${TABS.map(t => html`<a role="tab" href=${href.health(t.id)} aria-selected=${t.id === tab.id} aria-controls="health-panel">${t.label}</a>`)}</div>
    <div id="health-panel" role="tabpanel" aria-label=${tab.label}>
      <div class="tbar" style=${{ paddingBottom: 0 }}><p class="explain" style=${{ margin: 0 }}><${Term} id=${tab.term}>${tab.label}</${Term}>: ${tab.explain}</p><${DataSource} endpoint=${tab.endpoint} tool=${tab.tool} /></div>
      ${tab.id === 'hotspots' || tab.id === 'gods' ? html`<${SymbolTable} key=${tab.id} tab=${tab} keep=${keep} />`
        : tab.id === 'cycles' ? html`<${Cycles} keep=${keep} />`
        : tab.id === 'unreachable' ? html`<${Unreachable} keep=${keep} scope=${scope} />`
        : html`<${CoChange} keep=${keep} />`}
    </div>
  </div>`;
}

function SymbolTable({ tab, keep }) {
  const r = useApi(tab.endpoint);
  if (r.error) return html`<${ErrorState} error=${r.error} onRetry=${r.reload} />`;
  if (!r.data) return html`<${Loading} lines=${4} box=${false} />`;
  const rows = (r.data.hotspots || r.data.god_objects || []).filter(x => keep(x.file_path));
  return html`<${DataTable} caption=${tab.label} rows=${rows} initialSort=${{ key: 'fan_in', dir: -1 }} rowHref=${x => href.symbol(x.id)} filterLabel="Filter by name or file"
    columns=${[
      { key: 'qualified_name', label: 'Symbol', render: (x, to) => html`<a class="mono" href=${to}>${x.qualified_name}</a>` },
      { key: 'file_path', label: 'File', render: x => html`<span class="p"><${PathText} path=${x.file_path} /><i>:${x.line_start}</i></span>` },
      { key: 'fan_in', label: 'All callers', num: true, hint: 'callers' },
      { key: 'fan_out', label: 'Calls', num: true, hint: 'calls' },
      { key: 'modification_count', label: 'Commits', num: true, hint: 'commits' },
    ]} />
    <p class="note">Callers here include tests. A symbol's page splits production and test callers.</p>`;
}

function Cycles({ keep }) {
  const r = useApi('/api/graph/insights');
  if (r.error) return html`<${ErrorState} error=${r.error} onRetry=${r.reload} />`;
  if (!r.data) return html`<${Loading} lines=${4} box=${false} />`;
  const rows = (r.data.cycles || []).filter(c => c.symbols.length && keep(c.symbols[0].file)).map(c => ({
    id: c.symbols[0].id, names: c.symbols.map(s => s.qualified_name).join(' ⇄ '), file: c.symbols[0].file, size: c.symbols.length,
    files: new Set(c.symbols.map(s => s.file)).size,
  }));
  return html`<${DataTable} caption="Cycles" rows=${rows} initialSort=${{ key: 'files', dir: -1 }} rowHref=${x => href.symbol(x.id)} empty="No cycles found."
    columns=${[
      { key: 'names', label: 'Functions in the cycle', render: (x, to) => html`<a class="mono" href=${to}>${x.names}</a>` },
      { key: 'file', label: 'File', render: x => html`<span class="p"><${PathText} path=${x.file} /></span>` },
      { key: 'size', label: 'Functions', num: true },
      { key: 'files', label: 'Files', num: true },
    ]} />`;
}

function Unreachable({ keep, scope }) {
  const r = useApi('/api/overview', { scope });
  if (r.error) return html`<${ErrorState} error=${r.error} onRetry=${r.reload} />`;
  if (!r.data) return html`<${Loading} lines=${4} box=${false} />`;
  const rows = r.data.dead.items.filter(x => keep(x.file));
  return html`<${DataTable} caption="Unreachable code" rows=${rows} initialSort=${{ key: 'file', dir: 1 }} rowHref=${x => href.symbol(x.id)} empty="Nothing unreachable. Nice."
    columns=${[
      { key: 'qualified_name', label: 'Symbol', render: (x, to) => html`<a class="mono" href=${to}>${x.qualified_name}</a>` },
      { key: 'kind', label: 'Kind', render: x => html`<span class="kind">${x.kind}</span>` },
      { key: 'file', label: 'File', render: x => html`<span class="p"><${PathText} path=${x.file} /><i>:${x.line}</i></span>` },
      { key: 'scope', label: 'Where' },
    ]} />`;
}

function CoChange({ keep }) {
  const r = useApi('/api/coupling', { limit: 80 });
  if (r.error) return html`<${ErrorState} error=${r.error} onRetry=${r.reload} />`;
  if (!r.data) return html`<${Loading} lines=${4} box=${false} />`;
  const rows = (r.data.pairs || []).filter(p => keep(p.from_file) && keep(p.to_file)).map(p => ({ ...p, pct: Math.round(p.strength * 100) }));
  const max = Math.max(1, ...rows.map(x => x.pct));
  return html`<${DataTable} caption="Files that change together" rows=${rows} initialSort=${{ key: 'pct', dir: -1 }} rowHref=${p => href.file(p.from_file, 'health')} empty="No pairs of files change together often enough to report."
    columns=${[
      { key: 'from_file', label: 'File', render: (p, to) => html`<a class="p" href=${to}><${PathText} path=${p.from_file} /></a>` },
      { key: 'to_file', label: 'Changes with', render: p => html`<a class="p" href=${href.file(p.to_file, 'health')}><${PathText} path=${p.to_file} /></a>` },
      { key: 'co_changes', label: 'Shared commits', num: true },
      { key: 'pct', label: 'Strength', num: true, hint: 'cochange', render: p => html`<span style=${{ display: 'inline-flex', gap: '8px', alignItems: 'center' }}><span class="bar thread" style=${{ width: '80px' }}><i style=${{ width: `${(p.pct / max) * 100}%` }}></i></span>${p.pct}%</span>` },
    ]} />`;
}

