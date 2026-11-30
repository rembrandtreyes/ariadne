// Sortable, filterable table. Headers are real buttons with aria-sort; rows are clickable but the first
// cell always carries a real link, so keyboard and screen-reader users get the same navigation.
import { html, useMemo, useState } from '../lib.js';
import { navigate } from '../router.js';
import { Hint } from './ui.js';
import { plural } from '../format.js';

/**
 * columns: [{ key, label, num?, hint?, value?(row), render?(row) }]
 * rowHref(row) -> href | null
 */
export function DataTable({ columns, rows, rowHref, initialSort, filter = true, filterLabel = 'Filter rows', empty = 'Nothing to show.', caption, toolbar }) {
  const [q, setQ] = useState('');
  const [sort, setSort] = useState(initialSort || null);
  const val = (c, r) => (c.value ? c.value(r) : r[c.key]);
  const shown = useMemo(() => {
    let out = rows;
    const t = q.trim().toLowerCase();
    if (t) out = out.filter(r => columns.some(c => String(val(c, r) ?? '').toLowerCase().includes(t)));
    if (sort) {
      const c = columns.find(x => x.key === sort.key);
      if (c) {
        out = [...out].sort((a, b) => {
          const x = val(c, a), y = val(c, b);
          const d = typeof x === 'number' && typeof y === 'number' ? x - y : String(x ?? '').localeCompare(String(y ?? ''));
          return d * sort.dir;
        });
      }
    }
    return out;
  }, [rows, q, sort, columns]);
  const toggle = c => setSort(s => (s && s.key === c.key ? { key: c.key, dir: -s.dir } : { key: c.key, dir: c.num ? -1 : 1 }));
  return html`
    ${(filter || toolbar) && html`<div class="tbar">${filter ? html`<input class="input" type="search" placeholder=${filterLabel} aria-label=${filterLabel} value=${q} onInput=${e => setQ(e.currentTarget.value)} />` : html`<span></span>`}<span class="dim" style=${{ fontSize: '13px' }} role="status">${plural(shown.length, 'row')}${q ? ` of ${rows.length}` : ''}</span>${toolbar}</div>`}
    <div class="card"><div class="scroll" tabindex="0" role="region" aria-label=${caption || 'Table'}><table>
      ${caption && html`<caption class="sr">${caption}</caption>`}
      <thead><tr>${columns.map(c => html`<th class=${c.num ? 'num' : ''} aria-sort=${sort && sort.key === c.key ? (sort.dir > 0 ? 'ascending' : 'descending') : null} scope="col">
        <div class="th"><button type="button" class="sort" onClick=${() => toggle(c)}>${c.label}${sort && sort.key === c.key ? (sort.dir > 0 ? ' ↑' : ' ↓') : ''}</button>${c.hint && html`<${Hint} id=${c.hint} />`}</div></th>`)}</tr></thead>
      <tbody>${shown.length ? shown.map(r => {
        const to = rowHref ? rowHref(r) : null;
        return html`<tr class=${to ? 'link' : ''} onClick=${to ? e => { if (!e.target.closest('a,button')) navigate(to); } : null}>${columns.map((c, i) => html`<td class=${c.num ? 'num' : ''}>${c.render ? c.render(r, to && i === 0 ? to : null) : (i === 0 && to ? html`<a href=${to}>${String(val(c, r) ?? '')}</a>` : String(val(c, r) ?? ''))}</td>`)}</tr>`;
      }) : html`<tr><td colspan=${columns.length} class="dim">${q ? 'No rows match the filter.' : empty}</td></tr>`}</tbody>
    </table></div></div>`;
}
