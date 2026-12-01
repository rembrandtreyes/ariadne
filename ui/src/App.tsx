import { lazy, Suspense } from 'react';
import { useOverview } from './api';
import { setPrefs, usePrefs, useView, type View } from './lib/app-state';
import { Icon, Mark, type IconName } from './components/icons';

const Galaxy = lazy(() => import('./views/Galaxy'));
const Architecture = lazy(() => import('./views/Architecture'));
const Hotspots = lazy(() => import('./views/Hotspots'));

const NAV: { id: View; label: string; hint: string; icon: IconName }[] = [
  { id: 'galaxy', label: 'Galaxy', hint: 'every call', icon: 'galaxy' },
  { id: 'architecture', label: 'Architecture', hint: 'modules', icon: 'architecture' },
  { id: 'hotspots', label: 'Hotspots', hint: 'risk', icon: 'hotspots' },
];

function Facts() {
  const { scope } = usePrefs();
  const { data } = useOverview(scope);
  if (!data) return null;
  const f = (n: number) => n.toLocaleString('en-US');
  return (
    <>
      <h4>{data.repo.name ?? 'This repository'}</h4>
      <div className="facts">
        <div><b>{f(data.stats.files)}</b><span>files</span></div>
        <div><b>{f(data.stats.symbols)}</b><span>symbols</span></div>
        <div><b>{(data.stats.resolution_rate * 100).toFixed(0)}%</b><span>calls resolved</span></div>
        <div><b>{data.repo.has_git ? f(data.repo.commits) : '–'}</b><span>commits</span></div>
        <div><b className={data.hotspot_count ? 'bad' : ''}>{data.hotspot_count}</b><span>hotspots</span></div>
        <div><b className={data.module_cycles.length ? 'bad' : ''}>{data.module_cycles.length}</b><span>module cycles</span></div>
      </div>
    </>
  );
}

export function App() {
  const [view] = useView();
  const prefs = usePrefs();
  const V = view === 'architecture' ? Architecture : view === 'hotspots' ? Hotspots : Galaxy;
  return (
    <div className="app">
      <aside className="side" aria-label="Navigation">
        <div className="brand"><Mark /><div>Ariadne<small>dependency graph</small></div></div>
        <nav className="nav">
          {NAV.map(n => (
            <a key={n.id} href={`#/${n.id}`} aria-current={view === n.id ? 'page' : undefined}>
              <Icon name={n.icon} /><span className="l">{n.label}</span><span className="hint">{n.hint}</span>
            </a>
          ))}
        </nav>
        <Facts />
        <div className="grow" />
        <div className="seg" role="group" aria-label="Which code to include">
          <button aria-pressed={prefs.scope === 'prod'} onClick={() => setPrefs({ scope: 'prod' })}>Production</button>
          <button aria-pressed={prefs.scope === 'all'} onClick={() => setPrefs({ scope: 'all' })}>With tests</button>
        </div>
        <div className="seg theme" role="group" aria-label="Theme">
          <button aria-pressed={prefs.theme === 'dark'} onClick={() => setPrefs({ theme: 'dark' })}><Icon name="moon" size={14} /> Dark</button>
          <button aria-pressed={prefs.theme === 'light'} onClick={() => setPrefs({ theme: 'light' })}><Icon name="sun" size={14} /> Light</button>
        </div>
      </aside>
      <main>
        <Suspense fallback={<div className="loading">Loading…</div>}>
          <V key={`${view}-${prefs.scope}-${prefs.theme}`} />
        </Suspense>
      </main>
    </div>
  );
}
