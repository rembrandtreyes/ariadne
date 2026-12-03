import { lazy, Suspense, useCallback, useEffect, useState } from 'react';
import { MotionConfig } from 'motion/react';
import { HoverCard } from './components/HoverCard';
import { Icon, Mark } from './components/icons';
import { Palette } from './components/Palette';
import { setPrefs, usePrefs, useRoute } from './lib/app-state';
import { useModel } from './lib/model';

const MapView = lazy(() => import('./views/MapView'));
const TraceView = lazy(() => import('./views/Trace'));

export function App() {
  const route = useRoute();
  const prefs = usePrefs();
  const { model, error, loading } = useModel();
  const [pal, setPal] = useState(false);
  const closePal = useCallback(() => setPal(false), []);

  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
      if ((e.key === 'k' && (e.metaKey || e.ctrlKey)) || (e.key === '/' && !typing)) { e.preventDefault(); setPal(true); }
    };
    window.addEventListener('keydown', on);
    return () => window.removeEventListener('keydown', on);
  }, []);
  useEffect(() => {
    const name = model?.overview?.repo.name;
    document.title = `${route.view === 'trace' ? 'Impact' : 'Map'}${name ? ` · ${name}` : ''} · Ariadne`;
  }, [route.view, model?.overview?.repo.name]);

  const mac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
  return (
    <MotionConfig reducedMotion="user">
      <div className="app">
        <header className="top">
          <a className="brand" href="#/map" aria-label="Ariadne, codebase map">
            <Mark /><span>Ariadne</span>
            {model?.overview?.repo.name && <span className="repo mono">{model.overview.repo.name}</span>}
          </a>
          <nav className="tabs" aria-label="Views">
            <a href="#/map" aria-current={route.view === 'map' ? 'page' : undefined}><Icon name="map" />Map</a>
            <a href="#/impact" aria-current={route.view === 'trace' ? 'page' : undefined}><Icon name="trace" />Impact</a>
          </nav>
          <div className="grow" />
          <button className="cmdk" onClick={() => setPal(true)} aria-keyshortcuts="Meta+K Control+K /">
            <Icon name="search" /><span>Search functions, files…</span><kbd>{mac ? '⌘' : 'Ctrl'}</kbd><kbd>K</kbd>
          </button>
          {route.view === 'map' && (
            <button className="toggle" role="switch" aria-checked={prefs.scope === 'all'} aria-label="Show test files on the map" onClick={() => setPrefs({ scope: prefs.scope === 'all' ? 'prod' : 'all' })}>
              <span className="sw" aria-hidden="true" /><span className="lbl" aria-hidden="true">Show test files</span>
            </button>
          )}
          <button className="icon-btn" onClick={() => setPrefs({ theme: prefs.theme === 'dark' ? 'light' : 'dark' })}
            aria-label={prefs.theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}>
            <Icon name={prefs.theme === 'dark' ? 'sun' : 'moon'} size={17} />
          </button>
        </header>
        <main className="main">
          {error ? (
            <div className="state" role="alert">
              <div>
                <h1>{error.status === 0 ? 'Can’t reach the dashboard server' : 'The index couldn’t be loaded'}</h1>
                <p>{error.message}</p>
                <p className="note">Run <code>ariadne index</code> in your repository, then <code>ariadne dash</code>.</p>
              </div>
            </div>
          ) : (
            <Suspense fallback={<Loading />}>
              {loading || !model ? <Loading /> : route.view === 'trace' ? <TraceView model={model} id={route.id} onSearch={() => setPal(true)} /> : <MapView model={model} params={route.params} />}
            </Suspense>
          )}
        </main>
      </div>
      <Palette open={pal} onClose={closePal} model={model} />
      <HoverCard />
    </MotionConfig>
  );
}

function Loading() {
  return (
    <div className="state loading" aria-busy="true" aria-live="polite">
      <span className="sr">Loading the index…</span>
      <div className="skel" aria-hidden="true" />
    </div>
  );
}
