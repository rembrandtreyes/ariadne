// Impact: "I'm about to change X. What else changes, in what order, and what do I run?"
import { html, useEffect, useState } from '../lib.js';
import { useApi, fetchJSON, buildUrl } from '../api.js';
import { useStore } from '../store.js';
import { href, navigate } from '../router.js';
import { noteKnot } from '../thread.js';
import { copyText } from '../copy.js';
import { fmt, plural, lastTwo } from '../format.js';
import { Icon, Term, Explain, DataSource, Loading, ErrorState, CardHead, PathText } from '../components/ui.js';

export function ImpactView({ route }) {
  const id = route.segs[1];
  return id ? html`<${Plan} id=${id} route=${route} />` : html`<${Picker} route=${route} />`;
}

function Picker({ route }) {
  const scope = useStore(s => s.prefs.scope);
  const ov = useApi('/api/overview', { scope });
  const [q, setQ] = useState('');
  const [res, setRes] = useState({ items: [], loading: false, error: null });
  useEffect(() => { noteKnot(route.raw, { label: 'impact', facts: '' }); }, []);
  useEffect(() => {
    const t = q.trim();
    if (t.length < 2) { setRes({ items: [], loading: false, error: null }); return undefined; }
    const ctl = new AbortController();
    setRes(r => ({ ...r, loading: true }));
    const timer = setTimeout(() => fetchJSON(buildUrl('/api/search', { q: t, limit: 12 }), { signal: ctl.signal }).then(
      items => setRes({ items, loading: false, error: null }),
      error => { if (error.name !== 'AbortError') setRes({ items: [], loading: false, error }); },
    ), 120);
    return () => { clearTimeout(timer); ctl.abort(); };
  }, [q]);
  const suggestions = ov.data ? ov.data.most_depended_on.slice(0, 8) : [];
  return html`<div class="page">
    <h1 class="page-h">Plan a change safely</h1>
    <p class="lede">Pick the function, method or type you are about to change. Ariadne lists everything that depends on it, the order to update it in, and the tests to run.</p>
    <form class="search-box" role="search" onSubmit=${e => { e.preventDefault(); if (res.items[0]) navigate(href.impact(res.items[0].id)); }}>
      <${Icon} name="search" cls="sm" />
      <input class="input" type="search" value=${q} onInput=${e => setQ(e.currentTarget.value)} placeholder="Name of the symbol you will change, e.g. resolve_calls" aria-label="Symbol to change" autofocus />
    </form>
    ${res.error && html`<${ErrorState} error=${res.error} />`}
    ${q.trim().length >= 2 && !res.loading && !res.items.length && !res.error && html`<p class="note">No symbol matches “${q.trim()}”. Try part of the name.</p>`}
    ${res.items.length > 0 && html`<section class="card mt"><ul class="list cb">${res.items.map(s => html`<li><a href=${href.impact(s.id)}>${s.qualified_name || s.name}</a><span class="dim mono" style=${{ fontSize: '13px' }}>${lastTwo(s.file)}:${s.line_start} · ${plural(s.callers_prod ?? 0, 'caller')}</span></li>`)}</ul></section>`}
    ${suggestions.length > 0 && html`<h2 style=${{ fontSize: '15px', fontWeight: 600, marginTop: '28px' }}>Or start with what the most code depends on</h2>
      <div class="picker">${suggestions.map(s => html`<a href=${href.impact(s.id)} title=${`${s.file}:${s.line}`}>${s.qualified_name}</a>`)}</div>`}
  </div>`;
}

function testCommand(files) {
  const rust = files.length && files.every(f => /^tests\/[^/]+\.rs$/.test(f));
  if (rust) return `cargo test ${files.map(f => `--test ${f.slice(6, -3)}`).join(' ')}`;
  return null;
}

function Plan({ id, route }) {
  const scope = useStore(s => s.prefs.scope);
  const plan = useApi('/api/propose_edit_plan', { id });
  const sym = useApi('/api/symbol', { id });
  const p = plan.data, d = sym.data;

  const eo = p ? p.edit_order || [] : [];
  const prod = eo.filter(x => !x.is_test).map((x, i) => ({ ...x, n: i + 1 }));
  const tests = p ? p.affected_tests || [] : [];
  const testN = p ? (p.affected_test_count ?? tests.length) : 0;
  const byDepth = new Map();
  for (const x of prod) { if (!byDepth.has(x.depth)) byDepth.set(x.depth, []); byDepth.get(x.depth).push(x); }
  const byFile = new Map();
  for (const t of tests) byFile.set(t.file, (byFile.get(t.file) || 0) + 1);
  const testFiles = [...byFile].sort((a, b) => b[1] - a[1]);
  const cmd = testCommand(testFiles.map(([f]) => f));
  const flows = p ? Object.entries(p.execution_flows || {}) : [];
  const name = d ? d.symbol.qualified_name : p && p.symbol ? p.symbol.qualified_name : `symbol ${id}`;

  useEffect(() => {
    if (p) noteKnot(route.raw, { label: `plan · ${name}`, facts: `edit ${prod.length} production symbols, run ${testN} tests in ${testFiles.length} files` });
  }, [p, d]);

  if (plan.error) return html`<div class="page"><${ErrorState} error=${plan.error} onRetry=${plan.reload} title="The change plan could not load" /></div>`;
  if (!p) return html`<div class="page"><${Loading} /></div>`;

  const markdown = () => [
    `# Change plan: ${name}`,
    d ? `${d.symbol.file}:${d.symbol.line_start}` : '',
    '',
    'Edit in this order (each caller after what it depends on):',
    `0. ${name}${d ? ` (${d.symbol.file})` : ''}`,
    ...prod.map(x => `${x.n}. ${x.qualified_name} (${x.file}, ${x.depth} hop${x.depth > 1 ? 's' : ''} away)`),
    '',
    `Then run ${testN} affected tests${testFiles.length ? ' in:' : '.'}`,
    ...testFiles.map(([f, n]) => `- ${f} (${n})`),
    cmd ? `\nCommand: ${cmd}` : '',
  ].join('\n');

  return html`<div class="page">
    <div class="head-row"><div style=${{ flex: '1 1 520px' }}>
      <h1 class="page-h">Changing <a class="mono" href=${href.symbol(id)} style=${{ fontWeight: 500 }}>${name}</a> reaches ${plural(prod.length, 'production symbol')} and ${plural(testN, 'test')}</h1>
      <${Explain} block=${true}>Follow the <${Term} id="editorder">edit order</${Term}> top to bottom: each step only depends on code you have already updated. Then run the tests on the right.<//>
    </div>
    <div class="actions"><button type="button" class="btn pri" onClick=${() => copyText(markdown(), 'Change plan copied as Markdown')}><${Icon} name="copy" cls="sm" />Copy plan for agent</button><a class="btn" href=${href.impact()}>Change something else</a></div></div>
    <dl class="figs">
      <div class="fig"><dt><${Term} id="editorder">Production edits</${Term}></dt><dd>${fmt(prod.length)}<small>${byDepth.size ? `over ${plural(byDepth.size, 'hop')}` : 'nothing else to edit'}</small></dd></div>
      <div class="fig"><dt>Tests to run</dt><dd class=${testN === 0 && prod.length ? 'warn' : ''}>${fmt(testN)}<small>${testFiles.length ? `in ${plural(testFiles.length, 'file')}` : 'none reach it'}</small></dd></div>
      <div class="fig"><dt><${Term} id="flow">Execution flows</${Term}></dt><dd>${fmt(p.flow_count || 0)}<small>entry points that reach it</small></dd></div>
      <div class="fig"><dt><${Term} id="blast">Total dependents</${Term}></dt><dd>${fmt(p.total_dependents || 0)}<small>tests included</small></dd></div>
    </dl>
    ${p.cycle_detected && html`<div class="callout" role="note"><${Icon} name="info" /><p>Part of this code is in a <${Term} id="cycle">cycle</${Term}>, so there is no perfect order. Steps inside the cycle may need to change together.</p></div>`}
    <div class="g2 mt">
      <section class="card"><${CardHead} title="Edit order" side=${html`<${DataSource} endpoint=${`/api/propose_edit_plan?id=${id}`} tool="propose_edit_plan" />`} />
        <div class="cb">
          <div class="grp-h">The change</div>
          <ol class="steps"><li><span class="n">0</span><a class="me" href=${href.symbol(id)}>${name}</a><span class="dim mono" style=${{ fontSize: '13px' }}>${d ? lastTwo(d.symbol.file) : ''}</span></li></ol>
          ${[...byDepth].sort((a, b) => a[0] - b[0]).map(([k, xs]) => html`<div class="grp-h">${k === 1 ? 'Direct callers' : `Callers ${k} hops away`} <span class="dim">${xs.length}</span></div>
            <ol class="steps">${xs.map(x => html`<li><span class="n">${x.n}</span><a href=${href.symbol(x.symbol_id)}>${x.qualified_name}</a><span class="dim mono" style=${{ fontSize: '13px' }}>${lastTwo(x.file)}</span></li>`)}</ol>`)}
          ${!prod.length && html`<p class="note">No production code calls this, so nothing else needs editing.</p>`}
        </div></section>
      <section class="card"><${CardHead} title="Tests to run" side=${html`<span class="dim" style=${{ fontSize: '13px' }}>by file</span>`} />
        <div class="cb">${testFiles.length ? html`<ul class="list">${testFiles.map(([f, n]) => html`<li><span class="p"><${PathText} path=${f} /></span><span class="num">${n}</span></li>`)}</ul>
          ${cmd && html`<div class="cmd"><code tabindex="0" aria-label="Test command">${cmd}</code><button type="button" class="btn sm" onClick=${() => copyText(cmd, 'Test command copied')}>Copy</button></div>`}
          ${tests.length < testN && html`<p class="note">Showing ${fmt(tests.length)} of ${fmt(testN)} tests.</p>`}`
          : html`<div class="callout"><${Icon} name="info" /><p>No tests reach this code. Add one before changing it, so you can tell whether the change broke anything.</p></div>`}</div></section>
    </div>
    ${flows.length > 0 && html`<section class="card mt"><${CardHead} title=${html`<${Term} id="flow">Execution flows</${Term}> that pass through it`} side=${html`<span class="dim" style=${{ fontSize: '13px' }}>entry point → change</span>`} />
      <${Explain}>Each row is a feature path, from where execution starts to your change. If a path runs through your change, test that feature end to end.<//>
      <div class="cb">${flows.map(([fname, steps]) => html`<${Route} name=${fname} steps=${steps} target=${name} />`)}</div></section>`}
  </div>`;
}

function Route({ name, steps, target }) {
  const by = new Map();
  for (const s of steps) { if (!by.has(s.depth)) by.set(s.depth, []); by.get(s.depth).push(s); }
  return html`<div style=${{ margin: '6px 0 14px' }}><div class="dim" style=${{ fontSize: '13px', marginBottom: '6px' }}>${name.replace(/^flow:/, '')}</div>
    <div class="route" tabindex="0" role="region" aria-label=${`Execution flow ${name.replace(/^flow:/, '')}`}>${[...by].sort((a, b) => a[0] - b[0]).map(([k, xs]) => {
      const here = xs.some(x => x.qualified_name === target);
      return html`<div class="stop"><div class=${`dot${here ? ' me' : ''}`}></div><div class="d">${k === 0 ? 'entry' : `depth ${k}`}</div>
        ${xs.slice(0, 5).map(x => html`<span class=${`s${x.qualified_name === target ? ' me' : ''}`} title=${x.file} style=${x.qualified_name === target ? { color: 'var(--thread)', fontWeight: 500 } : null}>${x.qualified_name}</span>`)}
        ${xs.length > 5 && html`<span class="dim" style=${{ fontSize: '13px' }}>+${xs.length - 5} more</span>`}</div>`;
    })}</div></div>`;
}
