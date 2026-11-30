// Overview: the finding first, then the evidence. Built to answer "where should I look?" in one screen.
import { html, useEffect, useState } from '../lib.js';
import { useApi } from '../api.js';
import { useStore, setPref, setState } from '../store.js';
import { href } from '../router.js';
import { noteKnot } from '../thread.js';
import { fmt, pct, kfmt, plural, countWord, shortPath } from '../format.js';
import { Icon, Term, Hint, Explain, DataSource, ViewToggle, PathText, Bar, Loading, ErrorState, Empty, CardHead } from '../components/ui.js';
import { DataTable } from '../components/table.js';
import { HotspotScatter } from '../charts/scatter.js';

function headline(o) {
  if (!o.repo.has_git) return 'No git history, so risk shows structure only';
  const n = o.hotspot_count;
  if (n === 0) return 'No file stands out as a change hotspot';
  if (n === 1) return 'One file carries most of the change risk';
  if (n <= 4) return `${countWord(n)} files carry most of the change risk`;
  return `${fmt(n)} files are change hotspots`;
}

function StartHere() {
  return html`<section class="start" aria-labelledby="start-h">
    <div class="start-h"><div><h2 id="start-h">Start here</h2><p>Pick what you want to do. Underlined words explain themselves when you click them, and <kbd>⌘K</kbd> jumps to any function, file or module.</p></div>
      <button type="button" class="btn sm" onClick=${() => setPref('startDismissed', true)}>Got it, hide this</button></div>
    <div class="paths">
      <a class="path-card" href=${href.map()}><b><${Icon} name="compass" />Understand how it’s built</b><span>See the layers of the codebase, what depends on what, and where modules call each other in a loop.</span><small>Map · <kbd>g</kbd> <kbd>m</kbd></small></a>
      <a class="path-card" href=${href.impact()}><b><${Icon} name="wrench" />Change something safely</b><span>Pick the function you will edit and get everything it affects, the order to edit in, and the tests to run.</span><small>Impact · <kbd>g</kbd> <kbd>i</kbd></small></a>
      <a class="path-card" href=${href.health()}><b><${Icon} name="pulse" />Find risk and debt</b><span>Hotspots, cycles, unreachable code and files that always change together, as tables you can sort.</span><small>Health · <kbd>g</kbd> <kbd>h</kbd></small></a>
    </div></section>`;
}

export function Overview({ route }) {
  const scope = useStore(s => s.prefs.scope);
  const startDismissed = useStore(s => s.prefs.startDismissed);
  const ov = useApi('/api/overview', { scope });
  const files = useApi('/api/files', { scope });
  const arch = useApi('/api/architecture', { scope });
  const [chartView, setChartView] = useState('chart');
  const o = ov.data;

  useEffect(() => {
    if (!o) return;
    setState({ repoName: `${o.repo.name || 'this repository'} (${fmt(o.stats.files)} files, ${fmt(o.stats.symbols)} symbols${o.repo.has_git ? `, ${fmt(o.repo.commits)} commits` : ''})` });
    if (!route.sel) {
      const top = o.hotspots[0];
      noteKnot(route.raw, { label: 'overview', facts: `${o.hotspot_count} hotspots${top ? `; riskiest file ${top.path} (risk ${top.risk.toFixed(2)})` : ''}` });
    }
  }, [o]);

  if (ov.error) return html`<div class="page"><${ErrorState} error=${ov.error} onRetry=${ov.reload} /></div>`;
  if (!o) return html`<div class="page"><${Loading} /></div>`;
  if (o.stats.symbols === 0) {
    return html`<div class="page"><${Empty} title="This index is empty">Run <code>ariadne index .</code> in your repository, then refresh this page.<//></div>`;
  }

  const lead = o.hotspots.slice(0, Math.min(2, Math.max(1, o.hotspot_count)));
  const top = o.hotspots[0];
  const sel = route.sel && route.sel.kind === 'file' ? route.sel.id : null;
  const fileRows = files.data ? files.data.files : [];
  const ranked = [...fileRows].sort((a, b) => b.risk - a.risk).slice(0, 8);
  const maxCommits = files.data ? Math.max(1, files.data.max.commits) : 1;
  const maxCallers = files.data ? Math.max(1, files.data.max.callers_prod) : 1;
  const all = scope === 'all';
  const firstCycle = o.module_cycles[0];

  return html`<div class="page">
    ${!startDismissed && html`<${StartHere} />`}
    <h1 class="page-h">${headline(o)}</h1>
    <p class="lede">
      ${o.hotspot_count > 0 && lead.length
        ? html`${lead.map((f, i) => html`${i > 0 ? ' and ' : ''}<a href=${href.file(f.path)}><code>${shortPath(f.path)}</code></a>`)} ${lead.length > 1 ? 'change' : 'changes'} in more commits than most files and ${lead.length > 1 ? 'are' : 'is'} called from across the codebase, so a change there travels furthest. `
        : o.repo.has_git ? 'Changes are spread out: no file is both edited very often and called very widely. ' : 'Without git history, commits are unknown, so risk scores are zero. Index inside a git checkout to see change hotspots. '}
      Ariadne indexed ${fmt(o.stats.files)} files and ${fmt(o.stats.symbols)} symbols${o.repo.has_git ? ` from ${fmt(o.repo.commits)} commits (${o.repo.first_commit} to ${o.repo.last_commit})` : ''}.
    </p>
    <dl class="figs">
      <div class="fig"><dt><${Term} id="resolution">Calls resolved</${Term}></dt><dd>${pct(o.stats.resolution_rate, 1)}<small>${fmt(o.stats.resolved_calls)} of ${fmt(o.stats.calls)}</small></dd></div>
      <div class="fig"><dt><${Term} id="hotspot">Hotspots</${Term}></dt><dd class=${o.hotspot_count ? 'bad' : ''}>${fmt(o.hotspot_count)}<small>risk ${o.threshold} or more</small></dd></div>
      <div class="fig"><dt><${Term} id="cycle">Module cycles</${Term}></dt><dd class=${o.module_cycles.length ? 'bad' : ''}>${fmt(o.module_cycles.length)}<small class="mono">${firstCycle ? `${firstCycle.join(' ⇄ ')}` : 'none'}</small></dd></div>
      <div class="fig"><dt><${Term} id="unreachable">Unreachable</${Term}></dt><dd class=${o.dead.prod ? 'warn' : ''}>${fmt(all ? o.dead.prod + o.dead.test : o.dead.prod)}<small>${all ? `${fmt(o.dead.test)} of them in tests` : 'in production code'}${o.dead.fixture ? `, ${fmt(o.dead.fixture)} more in fixtures` : ''}</small></dd></div>
      <div class="fig"><dt><${Term} id="scope">Callers from tests</${Term}></dt><dd>${pct(o.stats.test_caller_share)}<small>of calls into production code</small></dd></div>
    </dl>
    ${top && top.risk >= o.threshold && html`<${Explain}><span class="callout thread" style=${{ display: 'flex' }}><${Icon} name="arrow" /><span class="grow">Where to start: <a href=${href.file(top.path)}><code>${shortPath(top.path)}</code></a> has the highest <${Term} id="risk">risk score</${Term}> (${top.risk.toFixed(2)}): ${plural(top.commits, 'commit')} and ${plural(top.callers_prod, 'production caller')}. Open it to see which of its functions carry that load.</span></span><//>`}
    <div class="g2 eq mt">
      <section class="card flex" aria-labelledby="sc-h">
        <${CardHead} title=${html`<span id="sc-h">How often each file changes, and how much depends on it</span>`} side=${html`<${ViewToggle} value=${chartView} onChange=${setChartView} /><${DataSource} endpoint=${`/api/files?scope=${scope}`} tool="get_complexity_hotspots" formula="risk = commits ÷ max × √(production callers ÷ max)" />`} />
        <${Explain}>Each dot is a file. Further right means changed in more commits; higher means more code calls into it. Files in the red corner are <${Term} id="hotspot">hotspots</${Term}>. Dot size is lines of code.<//>
        ${files.error ? html`<${ErrorState} error=${files.error} onRetry=${files.reload} />`
          : !files.data ? html`<div class="cb"><span class="skel box"></span></div>`
          : chartView === 'chart' ? html`<${HotspotScatter} files=${fileRows} max=${files.data.max} threshold=${files.data.threshold} scope=${scope} selected=${sel} />`
          : html`<div class="cb"><${DataTable} caption="Files by risk" rows=${fileRows} initialSort=${{ key: 'risk', dir: -1 }} rowHref=${f => href.file(f.path)} filterLabel="Filter files"
              columns=${[
                { key: 'path', label: 'File', render: (f, to) => html`<a href=${to}><${PathText} path=${f.path} /></a>` },
                { key: 'risk', label: 'Risk', num: true, hint: 'risk', render: f => html`<span class=${`score${f.risk >= 0.4 ? ' hot' : ''}`}>${f.risk.toFixed(2)}</span>` },
                { key: 'commits', label: 'Commits', num: true, hint: 'commits' },
                { key: 'callers_prod', label: 'Callers', num: true, hint: 'callers', value: f => (all ? f.callers_prod + f.callers_test : f.callers_prod) },
                { key: 'lines', label: 'Lines', num: true },
              ]} /></div>`}
      </section>
      <section class="card" aria-labelledby="rk-h">
        <${CardHead} title=${html`<span id="rk-h">Where to look first</span>`} side=${html`<span class="dim" style=${{ fontSize: '13px' }}>risk</span>`} />
        <ol class="rank">${ranked.map((f, i) => html`<li><a href=${href.file(f.path)} aria-label=${`${f.path}, risk ${f.risk.toFixed(2)}, ${f.commits} commits, ${f.callers_prod} production callers`}>
          <span class="n">${i + 1}</span><span class="p"><${PathText} path=${f.path} /></span><span class=${`score${f.risk >= o.threshold ? ' hot' : ''}`}>${f.risk.toFixed(2)}</span>
          <span class="bars"><span title=${`${f.commits} commits`}><${Bar} value=${f.commits} max=${maxCommits} tone="thread" /></span><span title=${`${f.callers_prod} production callers`}><${Bar} value=${all ? f.callers_prod + f.callers_test : f.callers_prod} max=${all ? Math.max(...fileRows.map(x => x.callers_prod + x.callers_test), 1) : maxCallers} tone=${f.risk >= o.threshold ? 'red' : ''} /></span></span></a></li>`)}</ol>
        <p class="note" style=${{ padding: '0 16px 14px' }}>Bars: <span style=${{ color: 'var(--thread)' }}>commits</span>, then ${all ? 'all' : 'production'} callers.</p>
      </section>
    </div>
    <section class="card mt" aria-labelledby="md-h">
      <${CardHead} title=${html`<span id="md-h">Modules, top layer first</span>`} side=${html`<a class="linkbtn" href=${href.map()}>Open the map</a><${DataSource} endpoint=${`/api/architecture?scope=${scope}`} tool="get_boundaries" />`} />
      <${Explain}>A <${Term} id="module">module</${Term}> is a top-level source folder. Its <${Term} id="layer">layer</${Term}> says how far down the call stack it sits: the top layer starts execution, and Foundation is used by everything.<//>
      <div class="cb">${arch.error ? html`<${ErrorState} error=${arch.error} onRetry=${arch.reload} />` : !arch.data ? html`<span class="skel l"></span><span class="skel l"></span>`
        : html`<${DataTable} caption="Modules" filter=${false} rows=${arch.data.modules} initialSort=${{ key: 'layer', dir: -1 }} rowHref=${m => href.module(m.name)}
            columns=${[
              { key: 'name', label: 'Module', render: (m, to) => html`<a class="mono" href=${to}>${m.name}/</a>${m.in_cycle ? html` <span class="tag red">cycle</span>` : ''}` },
              { key: 'layer', label: 'Layer', num: true, hint: 'layer', render: m => html`<span class="dim">${(arch.data.layers.find(l => l.index === m.layer) || {}).name || m.layer}</span>` },
              { key: 'files', label: 'Files', num: true },
              { key: 'symbols', label: 'Symbols', num: true },
              { key: 'lines', label: 'Lines', num: true, render: m => kfmt(m.lines) },
              { key: 'commits', label: 'Commits', num: true },
              { key: 'calls_in', label: 'Calls in', num: true, value: m => (all ? m.calls_in + m.calls_in_test : m.calls_in) },
              { key: 'calls_out', label: 'Calls out', num: true },
              { key: 'dead', label: 'Unreachable', num: true, hint: 'unreachable' },
            ]} />`}</div>
    </section>
    <div class="g3 mt">
      <section class="card"><${CardHead} title="Most depended on" side=${html`<${Hint} id="god" />`} />
        <div class="cb"><ul class="list">${o.most_depended_on.map(s => html`<li><a href=${href.symbol(s.id)} title=${`${s.file}:${s.line}`}>${s.qualified_name}</a><span class="num">${fmt(all ? s.callers_prod + s.callers_test : s.callers_prod)}${!all && s.callers_test ? html` <span class="dim">+${fmt(s.callers_test)}</span>` : ''}</span></li>`)}</ul>
        <p class="note">${all ? 'All callers.' : 'Production callers, then extra callers from tests.'}</p></div></section>
      <section class="card"><${CardHead} title="Cycles" side=${html`<span class="dim" style=${{ fontSize: '13px' }}>${fmt(o.module_cycles.length + o.symbol_cycles.length)}</span><${Hint} id="cycle" />`} />
        <div class="cb">${o.module_cycles.length + o.symbol_cycles.length === 0 ? html`<p class="note" style=${{ margin: 0 }}>No cycles found.</p>` : html`<ul class="list">
          ${o.module_cycles.map(c => html`<li><a href=${href.module(c[0])}>${c.join(' ⇄ ')}</a><span class="tag red">modules</span></li>`)}
          ${o.symbol_cycles.slice(0, 6).map(c => html`<li><a href=${href.symbol(c.symbols[0].id)} title=${c.symbols[0].file}>${c.symbols.map(s => s.qualified_name.split('::').pop()).join(' ⇄ ')}</a><span class="tag">functions</span></li>`)}
        </ul>${o.symbol_cycles.length > 6 && html`<p class="note"><a class="linkbtn" href=${href.health('cycles')}>All ${fmt(o.symbol_cycles.length)} function cycles</a></p>`}`}</div></section>
      <section class="card"><${CardHead} title="Unreachable code" side=${html`<span class="dim" style=${{ fontSize: '13px' }}>${fmt(o.dead.prod)}${all ? ` + ${fmt(o.dead.test)}` : ''}</span><${Hint} id="unreachable" />`} />
        <div class="cb">${(() => {
          const items = o.dead.items.filter(d => d.scope === 'prod' || (all && d.scope === 'test'));
          return items.length ? html`<ul class="list">${items.slice(0, 8).map(d => html`<li><a href=${href.symbol(d.id)} title=${`${d.file}:${d.line}`}>${d.qualified_name}</a><span class="kind">${d.kind}</span></li>`)}</ul>${items.length > 8 && html`<p class="note"><a class="linkbtn" href=${href.health('unreachable')}>All ${fmt(items.length)}</a></p>`}`
            : html`<p class="note" style=${{ margin: 0 }}>Nothing unreachable in ${all ? 'production or test' : 'production'} code.</p>`;
        })()}</div></section>
    </div>
  </div>`;
}
