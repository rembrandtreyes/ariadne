// Hash router. Every view and selection is a URL, so anything can be linked, bookmarked or reopened.
//   #/                      overview
//   #/map                   architecture map
//   #/symbol/<id>           symbol detail
//   #/impact[/<id>]         change planner
//   #/health[/<tab>]        findings tables
// Inspector selection rides in the query: ?sel=module:<name> | ?sel=file:<path>
import { useEffect, useState } from './lib.js';

export const VIEWS = ['overview', 'map', 'symbol', 'impact', 'health'];

export function parseHash(hash = location.hash) {
  const raw = hash.replace(/^#/, '');
  const [pathPart, queryPart = ''] = raw.split('?');
  const segs = pathPart.split('/').filter(Boolean).map(s => { try { return decodeURIComponent(s); } catch (_) { return s; } });
  const query = new URLSearchParams(queryPart);
  const view = segs[0] || 'overview';
  const sel = parseSel(query.get('sel'));
  return { view: VIEWS.includes(view) ? view : 'notfound', segs, query, sel, raw: `#/${pathPart.replace(/^\//, '')}${queryPart ? `?${queryPart}` : ''}` };
}

function parseSel(v) {
  if (!v) return null;
  const i = v.indexOf(':');
  if (i < 0) return null;
  const kind = v.slice(0, i), id = v.slice(i + 1);
  return (kind === 'module' || kind === 'file') && id ? { kind, id } : null;
}

export const href = {
  overview: () => '#/',
  map: () => '#/map',
  module: name => `#/map?sel=module:${encodeURIComponent(name)}`,
  file: (path, view = 'overview') => `#/${view === 'overview' ? '' : view}?sel=file:${encodeURIComponent(path)}`,
  symbol: id => `#/symbol/${encodeURIComponent(id)}`,
  impact: id => (id == null ? '#/impact' : `#/impact/${encodeURIComponent(id)}`),
  health: tab => (tab ? `#/health/${encodeURIComponent(tab)}` : '#/health'),
};

/** The same route with the inspector selection replaced (or cleared with null). */
export function withSel(route, sel) {
  const q = new URLSearchParams(route.query);
  if (sel) q.set('sel', `${sel.kind}:${sel.id}`); else q.delete('sel');
  const base = route.raw.split('?')[0];
  const qs = q.toString().replace(/%3A/gi, ':').replace(/%2F/gi, '/');
  return qs ? `${base}?${qs}` : base;
}

export function navigate(to) {
  if (location.hash === to) window.dispatchEvent(new HashChangeEvent('hashchange'));
  else location.hash = to;
}

export function useRoute() {
  const [route, setRoute] = useState(() => parseHash());
  useEffect(() => {
    const on = () => setRoute(parseHash());
    window.addEventListener('hashchange', on);
    return () => window.removeEventListener('hashchange', on);
  }, []);
  return route;
}
