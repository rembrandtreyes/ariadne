// Map: how the codebase is layered and what depends on what.
import { html, useEffect, useState } from '../lib.js';
import { useApi } from '../api.js';
import { useStore } from '../store.js';
import { navigate, withSel } from '../router.js';
import { noteKnot } from '../thread.js';
import { fmt, kfmt, plural } from '../format.js';
import { Term, Explain, DataSource, ViewToggle, Loading, ErrorState, Empty } from '../components/ui.js';
import { LayerMap } from '../charts/layermap.js';

const MODES = [['structure', 'Structure'], ['commits', 'Commits'], ['callers', 'Callers']];

export function MapView({ route }) {
  const scope = useStore(s => s.prefs.scope);
  const arch = useApi('/api/architecture', { scope });
  const files = useApi('/api/files', { scope: 'prod' });
  const [mode, setMode] = useState('structure');
  const [view, setView] = useState(() => (window.innerWidth < 760 ? 'table' : 'chart'));
  const selected = route.sel && route.sel.kind === 'module' ? route.sel.id : null;
  const a = arch.data;

  useEffect(() => {
    if (a && !route.sel) noteKnot(route.raw, { label: 'map', facts: `${a.modules.length} modules in ${a.layers.length} layers` });
  }, [a]);

  const onSelect = name => navigate(withSel(route, name === selected ? null : { kind: 'module', id: name }));
  const cycles = a ? new Set(a.modules.filter(m => m.in_cycle).map(m => m.cycle_id)).size : 0;
  const against = a ? a.edges.filter(e => e.kind === 'up') : [];

  return html`<div>
    <div class="mapbar">
      <div class="grow"><h1>How the code is layered</h1>
        <p>Each row is a <${Term} id="layer">layer</${Term}>: modules call down into the rows beneath them. Line weight is the number of calls.${a ? ` ${fmt(a.modules.length)} modules, ${fmt(a.layers.length)} layers${cycles ? `, ${plural(cycles, 'module cycle')}` : ''}.` : ''}</p>
        <${Explain} block=${true}>Click a module to trace it: <span style=${{ color: 'var(--thread)' }}>blue</span> lines show what calls into it, grey lines what it calls. <${Term} id="cycle">Cycles</${Term}> are dashed red; links <${Term} id="against">against the layers</${Term}> are dotted amber. Single calls appear only when a module is selected.<//>
      </div>
      <div class="maptools">
        ${view === 'chart' && html`<div class="legend" aria-hidden="true"><span><i class="ln"></i>calls</span><span><i class="ln cyc"></i>cycle</span><span><i class="ln up"></i>against layers</span><span><i class="ln sel"></i>into selection</span></div>`}
        ${view === 'chart' && html`<div class="seg" role="group" aria-label="Colour the file strips by">${MODES.map(([k, l]) => html`<button type="button" aria-pressed=${mode === k} onClick=${() => setMode(k)}>${l}</button>`)}</div>`}
        <${ViewToggle} value=${view} onChange=${setView} />
        <${DataSource} endpoint=${`/api/architecture?scope=${scope}`} tool="get_boundaries" formula="layer = longest chain of module-to-module calls (2+ calls) beneath the module" />
      </div>
    </div>
    ${arch.error ? html`<div class="page"><${ErrorState} error=${arch.error} onRetry=${arch.reload} /></div>`
      : !a ? html`<div class="page"><${Loading} lines=${1} /></div>`
      : !a.modules.length ? html`<div class="page"><${Empty} title="No modules to draw">Ariadne found no production source folders. Check that the repository was indexed from its root.<//></div>`
      : view === 'chart'
        ? html`<div class="mapwrap"><${LayerMap} arch=${a} files=${files.data ? files.data.files : []} mode=${mode} selected=${selected} onSelect=${onSelect} showTests=${scope === 'all'} /></div>`
        : html`<div class="page" style=${{ paddingTop: '12px' }}><${MapTable} arch=${a} route=${route} against=${against} /></div>`}
  </div>`;
}

function MapTable({ arch, route, against }) {
  const uses = new Map(), usedBy = new Map();
  for (const e of arch.edges) {
    if (!uses.has(e.from)) uses.set(e.from, []); uses.get(e.from).push(e);
    if (!usedBy.has(e.to)) usedBy.set(e.to, []); usedBy.get(e.to).push(e);
  }
  const listNames = (es, key) => (es || []).slice().sort((x, y) => y.calls - x.calls).map((e, i) => html`${i ? ', ' : ''}<a href=${withSel(route, { kind: 'module', id: e[key] })} class=${e.kind === 'cycle' ? 'tag red' : e.kind === 'up' ? 'tag amber' : ''}>${e[key]} <span class="dim">${e.calls}</span></a>`);
  return html`<div class="stack">
    ${arch.layers.map(L => html`<section class="card"><div class="ch"><h2>${L.name} <span class="dim" style=${{ fontWeight: 400 }}>· L${L.index}</span></h2></div>
      <div class="cb flush scroll"><table><caption class="sr">Modules in ${L.name}</caption>
        <thead><tr><th scope="col"><div class="th">Module</div></th><th scope="col" class="num"><div class="th">Lines</div></th><th scope="col"><div class="th">Uses (calls)</div></th><th scope="col"><div class="th">Used by (calls)</div></th></tr></thead>
        <tbody>${arch.modules.filter(m => m.layer === L.index).map(m => html`<tr>
          <td><a class="mono" href=${withSel(route, { kind: 'module', id: m.name })}>${m.name}/</a>${m.in_cycle ? html` <span class="tag red">cycle</span>` : ''}</td>
          <td class="num">${kfmt(m.lines)}</td>
          <td>${listNames(uses.get(m.name), 'to')}</td>
          <td>${listNames(usedBy.get(m.name), 'from')}</td></tr>`)}</tbody></table></div></section>`)}
    ${against.length > 0 && html`<section class="card"><div class="ch"><h2><${Term} id="against">Against the layers</${Term}></h2></div><div class="cb"><ul class="list">${against.map(e => html`<li><span class="p">${e.from} → ${e.to}</span><span class="num">${plural0(e.calls)}</span></li>`)}</ul></div></section>`}
  </div>`;
}

const plural0 = n => `${fmt(n)} call${n === 1 ? '' : 's'}`;
