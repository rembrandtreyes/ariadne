// App-wide state: the route (hash) and preferences. Kept dependency-free on purpose.
//   #/map                 codebase map (default)
//   #/map?module=db       ...with a module selected
//   #/map?file=src/x.rs   ...with a file open
//   #/impact              pick a function
//   #/impact/<symbol id>  what a change to that function could affect (#/trace/... still works)
import { useEffect, useState, useSyncExternalStore } from 'react';

export type Route = { view: 'map' | 'trace'; id: string | null; params: URLSearchParams };

function parse(): Route {
  const raw = location.hash.replace(/^#\/?/, '');
  const [path = '', query = ''] = raw.split('?');
  const [view, id] = path.split('/');
  return { view: view === 'impact' || view === 'trace' ? 'trace' : 'map', id: id ? decodeURIComponent(id) : null, params: new URLSearchParams(query) };
}

export function useRoute(): Route {
  const [r, setR] = useState(parse);
  useEffect(() => {
    const on = () => setR(parse());
    window.addEventListener('hashchange', on);
    return () => window.removeEventListener('hashchange', on);
  }, []);
  return r;
}

export const go = {
  map: (q?: Record<string, string>) => { location.hash = `#/map${q ? `?${new URLSearchParams(q)}` : ''}`; },
  trace: (id?: string) => { location.hash = id ? `#/impact/${encodeURIComponent(id)}` : '#/impact'; },
};

type Prefs = { scope: 'prod' | 'all'; theme: 'dark' | 'light' };
const KEY = 'ariadne.ui.prefs.v2';
let prefs: Prefs = (() => {
  try { return { scope: 'prod', theme: 'dark', ...(JSON.parse(localStorage.getItem(KEY) || '{}') as Partial<Prefs>) }; }
  catch { return { scope: 'prod', theme: 'dark' }; }
})();
const subs = new Set<() => void>();
export function setPrefs(p: Partial<Prefs>) {
  prefs = { ...prefs, ...p };
  try { localStorage.setItem(KEY, JSON.stringify(prefs)); } catch { /* storage blocked: keep in memory */ }
  document.documentElement.dataset.theme = prefs.theme;
  subs.forEach(f => f());
}
export function usePrefs(): Prefs {
  return useSyncExternalStore(cb => { subs.add(cb); return () => subs.delete(cb); }, () => prefs);
}
document.documentElement.dataset.theme = prefs.theme;
