// Small app-wide state: route (hash), scope and theme. Kept dependency-free on purpose.
import { useEffect, useState, useSyncExternalStore } from 'react';

export type View = 'galaxy' | 'architecture' | 'hotspots';
const VIEWS: View[] = ['galaxy', 'architecture', 'hotspots'];

export function useView(): [View, (v: View) => void] {
  const read = (): View => {
    const v = location.hash.replace(/^#\/?/, '').split(/[/?]/)[0] as View;
    return VIEWS.includes(v) ? v : 'galaxy';
  };
  const [view, setView] = useState<View>(read);
  useEffect(() => {
    const on = () => setView(read());
    window.addEventListener('hashchange', on);
    return () => window.removeEventListener('hashchange', on);
  }, []);
  return [view, (v: View) => { location.hash = `#/${v}`; }];
}

type Prefs = { scope: 'prod' | 'all'; theme: 'dark' | 'light' };
const KEY = 'ariadne.ui.prefs.v1';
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
