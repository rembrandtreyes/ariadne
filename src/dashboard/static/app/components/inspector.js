// Right-hand inspector for a module or a file. It opens over Overview, Map and Health without leaving them.
import { html, useEffect } from '../lib.js';
import { useApi } from '../api.js';
import { useStore } from '../store.js';
import { href, withSel, navigate } from '../router.js';
import { noteKnot } from '../thread.js';
import { fmt, kfmt, plural } from '../format.js';
import { Icon, Term, Bar, EditorLink, ErrorState, Loading, Explain } from './ui.js';

export function Inspector({ route }) {
  const close = () => navigate(withSel(route, null));
  return html`<aside class="insp" aria-label="Inspector">
    ${route.sel.kind === 'module'
      ? html`<${ModuleInspector} name=${route.sel.id} route=${route} close=${close} />`
      : html`<${FileInspector} path=${route.sel.id} route=${route} close=${close} />`}
  </aside>`;
}

function Head({ title, sub, close }) {
  return html`<div class="ih"><div class="t"><h2>${title}</h2>${sub && html`<div class="sub">${sub}</div>`}</div><button type="button" class="iconbtn" aria-label="Close inspector (Esc)" title="Close (Esc)" onClick=${close}><${Icon} name="close" /></button></div>`;
}

function ModuleInspector({ name, route, close }) {
  const scope = useStore(s => s.prefs.scope);
  const { data, error, loading, reload } = useApi('/api/module', { name, scope });
  const arch = useApi('/api/architecture', { scope });
  useEffect(() => {
    if (data && data.module) noteKnot(route.raw, { label: `${name}/`, facts: `module, ${data.module.symbols} symbols, ${data.module.calls_in} calls in, ${data.module.calls_out} out` });
  }, [data]);
  if (error) return html`<${Head} title=${`${name}/`} close=${close} /><${ErrorState} error=${error} onRetry=${reload} />`;
  if (!data) return html`<${Head} title=${`${name}/`} close=${close} /><div class="is">${loading && html`<${Loading} box=${false} />`}</div>`;
  const m = data.module;
  const layers = arch.data ? arch.data.layers : [];
  const layer = layers.find(l => l.index === m.layer);
  const max = Math.max(1, ...data.uses.map(u => u.calls), ...data.used_by.map(u => u.calls));
  const edge = (e) => html`<div class="eb"><a href=${e.module === 'tests' ? href.health() : withSel(route, { kind: 'module', id: e.module })}>${e.module}/</a><${Bar} value=${e.calls} max=${max} tone=${e.module === 'tests' ? '' : 'thread'} /><span class="num">${fmt(e.calls)}</span></div>`;
  return html`
    <${Head} title=${`${name}/`} sub=${layer ? html`<${Term} id="layer">${layer.name}</${Term}>${m.in_cycle ? html` · <span class="tag red">in a cycle</span>` : ''}` : null} close=${close} />
    <div class="is"><dl class="kv">
      <div><dt>symbols</dt><dd>${fmt(m.symbols)}</dd></div><div><dt>files</dt><dd>${fmt(m.files)}</dd></div><div><dt>lines</dt><dd>${kfmt(m.lines)}</dd></div>
      <div><dt><${Term} id="commits">commits</${Term}></dt><dd>${fmt(m.commits)}</dd></div><div><dt>calls in</dt><dd>${fmt(m.calls_in)}</dd></div><div><dt>calls out</dt><dd>${fmt(m.calls_out)}</dd></div>
    </dl></div>
    <div class="is"><h3>Uses</h3><${Explain}>Modules this one calls into, by number of calls.</${Explain}>${data.uses.length ? data.uses.map(edge) : html`<p class="note" style=${{ margin: 0 }}>Calls nothing outside itself.</p>`}</div>
    <div class="is"><h3>Used by</h3>${data.used_by.length ? data.used_by.map(edge) : html`<p class="note" style=${{ margin: 0 }}>Nothing outside it calls in. It may be an entry point.</p>`}</div>
    <div class="is"><h3>Files by <${Term} id="risk">risk</${Term}></h3><ul class="list">${data.files.slice(0, 12).map(f => html`<li><a href=${withSel(route, { kind: 'file', id: f.path })} title=${f.path}>${f.path.split('/').pop()}</a><span class=${`score${f.risk >= 0.4 ? ' hot' : ''}`}>${f.risk.toFixed(2)}</span></li>`)}</ul>${data.files.length > 12 && html`<p class="note">${plural(data.files.length - 12, 'more file')}</p>`}</div>
    <div class="is"><h3>Most called here</h3><ul class="list">${data.top_symbols.map(s => html`<li><a href=${href.symbol(s.id)} title=${`${s.file}:${s.line}`}>${s.qualified_name}</a><span class="num">${fmt(scope === 'all' ? s.callers_prod + s.callers_test : s.callers_prod)}</span></li>`)}</ul></div>`;
}

function FileInspector({ path, route, close }) {
  const scope = useStore(s => s.prefs.scope);
  const { data, error, loading, reload } = useApi('/api/file', { path });
  useEffect(() => {
    if (data && data.file) {
      const f = data.file;
      noteKnot(route.raw, { label: path.split('/').pop(), facts: `${path}: ${f.commits} commits, ${f.callers_prod} production callers, risk ${f.risk.toFixed(2)}` });
    }
  }, [data]);
  if (error) return html`<${Head} title=${path} close=${close} /><${ErrorState} error=${error} onRetry=${reload} />`;
  if (!data) return html`<${Head} title=${path} close=${close} /><div class="is">${loading && html`<${Loading} box=${false} />`}</div>`;
  const f = data.file;
  const syms = [...data.symbols].sort((a, b) => (scope === 'all' ? (b.callers_prod + b.callers_test) - (a.callers_prod + a.callers_test) : b.callers_prod - a.callers_prod));
  const hot = f.risk >= 0.4;
  return html`
    <${Head} title=${path} sub=${html`${f.module}/ · ${f.language}${f.scope !== 'prod' ? html` · <span class="tag">${f.scope}</span>` : ''}`} close=${close} />
    <div class="is"><dl class="kv">
      <div><dt><${Term} id="risk">risk</${Term}></dt><dd class=${hot ? 'bad' : ''}>${f.risk.toFixed(2)}</dd></div>
      <div><dt><${Term} id="commits">commits</${Term}></dt><dd>${fmt(f.commits)}</dd></div>
      <div><dt><${Term} id="callers">callers</${Term}></dt><dd>${fmt(scope === 'all' ? f.callers_prod + f.callers_test : f.callers_prod)}</dd></div>
      <div><dt>lines</dt><dd>${kfmt(f.lines)}</dd></div><div><dt>symbols</dt><dd>${fmt(f.symbols)}</dd></div><div><dt><${Term} id="unreachable">unreachable</${Term}></dt><dd>${fmt(f.dead)}</dd></div>
    </dl>
    ${f.callers_test > 0 && html`<p class="note">${scope === 'all' ? `${fmt(f.callers_test)} of these calls come from tests.` : `Tests add ${plural(f.callers_test, 'more call')}.`}</p>`}
    <${Explain}>${hot ? 'This is a hotspot: it changes often and a lot of production code calls into it. Keep changes small and well tested.' : f.commits === 0 ? 'No commits touched this file in the indexed history.' : 'Below the hotspot threshold.'}</${Explain}>
    <div class="actions" style=${{ marginTop: '10px' }}><${EditorLink} abs=${f.absolute_path} line=${1} cls="btn sm" /><a class="btn sm" href=${href.module(f.module)}><${Icon} name="map" cls="sm" />Show ${f.module}/ on the map</a></div></div>
    <div class="is"><h3>Symbols by ${scope === 'all' ? '' : 'production '}callers</h3><ul class="list">${syms.slice(0, 25).map(s => html`<li><a href=${href.symbol(s.id)} title=${`line ${s.line_start}`}>${s.qualified_name}</a><span class="num">${fmt(scope === 'all' ? s.callers_prod + s.callers_test : s.callers_prod)}${s.is_dead ? html` <span class="tag red">unreachable</span>` : ''}</span></li>`)}</ul>${syms.length > 25 && html`<p class="note">${plural(syms.length - 25, 'more symbol')} in this file.</p>`}</div>`;
}
