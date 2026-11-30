// Boot: render the app, wire global shortcuts, and keep data fresh when the index changes.
import { html, render } from './lib.js';
import { getState, setState, setPref, applyTheme } from './store.js';
import { fetchJSON, clearCache } from './api.js';
import { navigate, href } from './router.js';
import { App } from './components/shell.js';

applyTheme(getState().prefs.theme);

// ---- index freshness: poll /api/health; when the index changes, drop cached data and refetch ----
let known = null;
async function poll() {
  try {
    const h = await fetchJSON('/api/health', { timeout: 8000 });
    const stamp = `${h.last_indexed || ''}|${h.generation ?? ''}`;
    const wasOffline = !getState().online;
    if (known !== null && stamp !== known) {
      clearCache();
      setState(s => ({ health: h, online: true, dataVersion: s.dataVersion + 1 }));
      import('./store.js').then(m => m.toast('The index changed. Showing the latest data.'));
    } else if (wasOffline) {
      clearCache();
      setState(s => ({ health: h, online: true, dataVersion: s.dataVersion + 1 }));
    } else {
      setState({ health: h, online: true });
    }
    known = stamp;
  } catch (_) {
    setState({ online: false });
  }
}
poll();
setInterval(() => { if (document.visibilityState === 'visible') poll(); }, 15000);
document.addEventListener('visibilitychange', () => { if (document.visibilityState === 'visible') poll(); });
setInterval(() => setState(s => ({ clock: (s.clock || 0) + 1 })), 60000); // refresh "x min ago" labels

// ---- global keyboard shortcuts (ignored while typing or when a dialog is open) ----
let gAt = 0;
document.addEventListener('keydown', e => {
  const s = getState();
  if ((e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    setState({ paletteOpen: !s.paletteOpen });
    return;
  }
  const el = document.activeElement;
  const typing = el && (/^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) || el.isContentEditable);
  if (typing || s.paletteOpen || s.dialog || e.metaKey || e.ctrlKey || e.altKey) return;
  if (e.key === '/') { e.preventDefault(); setState({ paletteOpen: true }); return; }
  if (e.key === '?') { e.preventDefault(); setState({ dialog: { kind: 'shortcuts' } }); return; }
  if (e.key === 't') { setPref('scope', s.prefs.scope === 'all' ? 'prod' : 'all'); return; }
  if (e.key === 'Escape') {
    if (location.hash.includes('sel=')) {
      const base = location.hash.split('?')[0] || '#/';
      const q = new URLSearchParams(location.hash.split('?')[1] || '');
      q.delete('sel');
      navigate(q.toString() ? `${base}?${q}` : base);
    }
    return;
  }
  if (e.key === 'g') { gAt = Date.now(); return; }
  if (Date.now() - gAt < 1000) {
    const to = { o: href.overview(), m: href.map(), i: href.impact(), h: href.health() }[e.key];
    gAt = 0;
    if (to) { e.preventDefault(); navigate(to); }
  }
});

const root = document.getElementById('app');
root.textContent = '';
render(html`<${App} />`, root);
