// Symbol: what it is, what it does, who depends on it, and what a change would touch.
import { html, useEffect, useState } from '../lib.js';
import { useApi } from '../api.js';
import { useStore, setPref } from '../store.js';
import { href } from '../router.js';
import { noteKnot } from '../thread.js';
import { copyText } from '../copy.js';
import { fmt, plural, langOf, lastTwo } from '../format.js';
import { highlightLine } from '../highlight.js';
import { Icon, Term, Explain, DataSource, ViewToggle, EditorLink, Loading, ErrorState, CardHead, PathText } from '../components/ui.js';
import { DataTable } from '../components/table.js';
import { Ripple } from '../charts/ripple.js';

const SHOW_LINES = 80;

export function SymbolView({ route }) {
  const id = route.segs[1];
  const scope = useStore(s => s.prefs.scope);
  const sym = useApi(id ? '/api/symbol' : null, { id });
  const src = useApi(id ? '/api/source' : null, { id, context: 0 });
  const blast = useApi(id ? '/api/blast_radius' : null, { id, depth: 4 });
  const d = sym.data;

  useEffect(() => {
    if (!d) return;
    const s = d.symbol, m = d.metrics;
    noteKnot(route.raw, { label: s.qualified_name, facts: `${s.file}:${s.line_start}, ${m.callers_prod} production callers (+${m.callers_test} from tests), blast radius ${d.blast.prod} production of ${d.blast.total}` });
  }, [d]);

  if (!id) return html`<div class="page"><${ErrorState} title="No symbol given" error=${{ message: 'Search for a function, method or type with ⌘K.' }} /></div>`;
  if (sym.error) return html`<div class="page"><${ErrorState} error=${sym.error} onRetry=${sym.reload} title=${sym.error.status === 404 ? 'This symbol is not in the index' : 'This symbol could not load'} /></div>`;
  if (!d) return html`<div class="page"><${Loading} /></div>`;

  const s = d.symbol, m = d.metrics, b = d.blast;
  const all = scope === 'all';
  const callers = d.callers.filter(c => all || c.scope === 'prod');
  const hiddenTests = d.callers.length - callers.length;
  const lines = s.line_end - s.line_start + 1;

  const guidance = s.is_dead ? 'Nothing calls this and it is not an entry point. It may be safe to delete; check for dynamic use first.'
    : m.callers_prod === 0 && m.callers_test > 0 ? `Only tests call this (${plural(m.callers_test, 'test caller')}). Changing it affects no production code directly.`
    : m.callers_prod === 0 ? 'No production code calls this directly. It may be an entry point (such as main or a request handler) or be called dynamically.'
    : html`Before you change this: ${plural(m.callers_prod, 'production function')} ${m.callers_prod === 1 ? 'calls' : 'call'} it directly, and ${plural(b.prod, 'production symbol')} ${b.prod === 1 ? 'is' : 'are'} within ${plural(b.max_depth, 'hop')}. <a href=${href.impact(s.id)}>Plan a change</a> gives the order to edit in and the tests to run.`;

  return html`<div class="page">
    <div class="head-row">
      <div style=${{ flex: '1 1 480px' }}>
        <div class="meta"><span class="kind">${s.kind}</span><span>in <a class="mono" href=${href.module(s.module)}>${s.module}/</a></span>${s.scope !== 'prod' && html`<span class="tag">${s.scope}</span>`}${s.is_dead && html`<span class="tag red"><${Term} id="unreachable">unreachable</${Term}></span>`}${s.is_exported && html`<span class="tag">public</span>`}</div>
        <h1 class="page-h sym" style=${{ marginTop: '6px' }}>${s.qualified_name}</h1>
        <div class="meta" style=${{ marginTop: '6px' }}><a href=${href.file(s.file)}><code>${s.file}:${s.line_start}</code></a></div>
        ${s.signature && html`<div class="meta" style=${{ marginTop: '4px' }}><code>${s.signature}</code></div>`}
      </div>
      <div class="actions">
        <a class="btn pri" href=${href.impact(s.id)}><${Icon} name="wrench" cls="sm" />Plan a change</a>
        <${EditorLink} abs=${s.absolute_path} line=${s.line_start} />
        <button type="button" class="btn" onClick=${() => copyText(symbolMarkdown(d), 'Symbol context copied as Markdown')} title="Copy name, location, callers and blast radius as Markdown for an AI agent"><${Icon} name="copy" cls="sm" />Copy for agent</button>
      </div>
    </div>
    <dl class="figs">
      <div class="fig"><dt><${Term} id="callers">Callers</${Term}></dt><dd>${fmt(all ? m.callers_prod + m.callers_test : m.callers_prod)}<small>${all ? `${fmt(m.callers_prod)} in production` : m.callers_test ? `+${fmt(m.callers_test)} from tests` : 'none from tests'}</small></dd></div>
      <div class="fig"><dt><${Term} id="calls">Calls</${Term}></dt><dd>${fmt(m.callees)}<small>other functions</small></dd></div>
      <div class="fig"><dt><${Term} id="blast">Blast radius</${Term}></dt><dd class=${b.prod >= 20 ? 'bad' : b.prod >= 8 ? 'warn' : ''}>${fmt(all ? b.total : b.prod)}<small>${all ? `${fmt(b.prod)} in production` : `of ${fmt(b.total)} incl. tests`}</small></dd></div>
      <div class="fig"><dt><${Term} id="commits">Commits</${Term}></dt><dd>${m.commits == null ? '–' : fmt(m.commits)}<small>${m.authors ? plural(m.authors, 'author') : 'no history'}${m.is_volatile ? ', volatile' : ''}</small></dd></div>
      <div class="fig"><dt>Lines</dt><dd>${fmt(lines)}<small>${s.line_start}–${s.line_end}</small></dd></div>
    </dl>
    <${Explain}><span class="callout thread" style=${{ display: 'flex' }}><${Icon} name="arrow" /><span class="grow">${guidance}</span></span><//>
    <div class="g2 mt">
      <div class="stack">
        <section class="card"><${CardHead} title="What it does" side=${html`<span class="dim" style=${{ fontSize: '13px' }}>from the call graph</span>`} />
          <div class="cb"><p style=${{ margin: 0, fontSize: '15px', lineHeight: 1.6, color: 'var(--ink2)' }}>${d.description || 'No description available.'}</p>
          <${Explain}>This summary is assembled from structure (who calls it, what it calls). An agent connected to Ariadne over MCP can explain intent with <code>why_symbol</code>.<//></div></section>
        <${SourceCard} src=${src} s=${s} />
      </div>
      <div class="stack">
        <${BlastCard} blast=${b} items=${blast} s=${s} scope=${scope} />
        <section class="card"><${CardHead} title=${html`Called by <span class="dim" style=${{ fontWeight: 400 }}>${fmt(callers.length)}</span>`} side=${html`<${DataSource} endpoint=${`/api/symbol?id=${s.id}`} tool="get_dependents" />`} />
          <div class="cb">${grouped(callers, 'Nothing calls this.')}${hiddenTests > 0 && html`<p class="note">${plural(hiddenTests, 'test caller')} hidden. <button type="button" class="linkbtn" onClick=${() => setPref('scope', 'all')}>Show tests</button></p>`}</div></section>
        <section class="card"><${CardHead} title=${html`Calls <span class="dim" style=${{ fontWeight: 400 }}>${fmt(d.callees.length)}</span>`} side=${html`<${DataSource} endpoint=${`/api/symbol?id=${s.id}`} tool="get_dependencies" />`} />
          <div class="cb">${grouped(d.callees, 'Calls nothing Ariadne could resolve. Library and standard-library calls are not counted.')}</div></section>
      </div>
    </div>
  </div>`;
}

function grouped(list, empty) {
  if (!list.length) return html`<p class="note" style=${{ margin: 0 }}>${empty}</p>`;
  const by = new Map();
  for (const c of list) { if (!by.has(c.module)) by.set(c.module, []); by.get(c.module).push(c); }
  return [...by].sort((a, b) => b[1].length - a[1].length).map(([mod, cs]) => html`<div class="grp-h">${mod}/ <span class="dim">${cs.length}</span></div><ul class="list">${cs.slice(0, 12).map(c => html`<li><a href=${href.symbol(c.id)} title=${`${c.file}:${c.line}`}>${c.qualified_name}</a><span class="kind">${c.scope === 'test' ? 'test' : c.kind}</span></li>`)}${cs.length > 12 && html`<li class="dim">+${cs.length - 12} more</li>`}</ul>`);
}

function SourceCard({ src, s }) {
  const [full, setFull] = useState(false);
  if (src.error) return html`<section class="card"><${CardHead} title="Source" /><div class="cb"><p class="note" style=${{ margin: 0 }}>Source is unavailable: ${src.error.message} The file may have moved since the last index.</p></div></section>`;
  if (!src.data) return html`<section class="card"><${CardHead} title="Source" /><div class="cb"><span class="skel l"></span><span class="skel l"></span><span class="skel l"></span></div></section>`;
  const lang = langOf(s.file);
  const all = (src.data.code || '').split('\n');
  const shown = full ? all : all.slice(0, SHOW_LINES);
  const start = src.data.line_start || s.line_start;
  return html`<section class="card"><${CardHead} title="Source" side=${html`<span class="dim mono" style=${{ fontSize: '13px' }}>${lastTwo(s.file)}:${start}–${src.data.line_end}</span><${EditorLink} abs=${s.absolute_path} line=${s.line_start} cls="iconbtn"><${Icon} name="editor" cls="sm" label="Open in editor" /><//>`} />
    <div class="code" role="region" aria-label=${`Source of ${s.qualified_name}`} tabindex="0">${shown.map((l, i) => html`<span class="ln" data-n=${start + i}>${highlightLine(l, lang)}</span>`)}${all.length > shown.length && html`<div class="more"><button type="button" class="linkbtn" onClick=${() => setFull(true)}>Show all ${fmt(all.length)} lines</button></div>`}</div></section>`;
}

function BlastCard({ blast, items, s, scope }) {
  const [view, setView] = useState('chart');
  const all = scope === 'all';
  const rows = items.data ? items.data.items.filter(b => all || b.scope === 'prod') : [];
  return html`<section class="card"><${CardHead} title=${html`<${Term} id="blast">Blast radius</${Term}>`} side=${html`<${ViewToggle} value=${view} onChange=${setView} /><${DataSource} endpoint=${`/api/blast_radius?id=${s.id}&depth=4`} tool="blast_radius" />`} />
    <${Explain}>Rings are hops: the inner ring is direct callers, each ring out is their callers. <span style=${{ color: 'var(--thread)' }}>Filled</span> dots are production code; hollow dots are tests.<//>
    ${blast.total === 0 ? html`<div class="cb"><p class="note" style=${{ margin: 0 }}>Nothing depends on this, so changing it affects no other code.</p></div>`
      : items.error ? html`<${ErrorState} error=${items.error} onRetry=${items.reload} />`
      : !items.data ? html`<div class="cb"><span class="skel box" style=${{ marginTop: 0 }}></span></div>`
      : view === 'chart'
        ? html`<${Ripple} blast=${items.data} items=${items.data.items} center=${s.qualified_name} scope=${scope} /><div class="cb" style=${{ paddingTop: 0 }}><div class="legend"><span><i class="dot"></i>${plural(blast.prod, 'production symbol')}</span><span><i class="dot hollow"></i>${plural(blast.total - blast.prod, 'test')}</span></div>${items.data.truncated && html`<p class="note">Showing the first ${fmt(items.data.items.length)} of ${fmt(items.data.total)}.</p>`}</div>`
        : html`<div class="cb"><${DataTable} caption="Blast radius" rows=${rows} initialSort=${{ key: 'depth', dir: 1 }} rowHref=${b => href.symbol(b.id)} filterLabel="Filter affected symbols"
            columns=${[
              { key: 'qualified_name', label: 'Symbol', render: (b, to) => html`<a class="mono" href=${to}>${b.qualified_name}</a>` },
              { key: 'file', label: 'File', render: b => html`<span class="p"><${PathText} path=${b.file} /></span>` },
              { key: 'depth', label: 'Hops', num: true },
              { key: 'scope', label: 'Scope' },
            ]} /></div>`}
  </section>`;
}

function symbolMarkdown(d) {
  const s = d.symbol, m = d.metrics, b = d.blast;
  const prodCallers = d.callers.filter(c => c.scope === 'prod');
  return [
    `# ${s.qualified_name} (${s.kind})`,
    `Location: ${s.file}:${s.line_start}-${s.line_end}`,
    s.signature ? `Signature: \`${s.signature}\`` : '',
    '',
    d.description || '',
    '',
    `- Callers: ${m.callers_prod} production, ${m.callers_test} from tests`,
    `- Calls: ${m.callees} functions`,
    `- Blast radius: ${b.prod} production symbols, ${b.total} including tests, within ${b.max_depth} hops`,
    m.commits != null ? `- Commits touching it: ${m.commits} by ${m.authors} author(s)` : '',
    '',
    prodCallers.length ? 'Production callers:' : '',
    ...prodCallers.slice(0, 25).map(c => `- ${c.qualified_name} (${c.file}:${c.line})`),
    '',
    `For an edit order and the tests to run, call Ariadne's MCP tool propose_edit_plan for this symbol.`,
  ].filter((l, i, a) => !(l === '' && a[i - 1] === '')).join('\n');
}
