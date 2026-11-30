// Global UI state: a tiny subscribable store. Preferences persist to localStorage when available.
import { useEffect, useReducer, useRef } from './lib.js';

const PREFS_KEY = 'ariadne.prefs.v1';
const DEFAULT_PREFS = { theme: 'system', explain: true, editor: 'vscode', startDismissed: false, scope: 'prod' };

function loadPrefs() {
  try {
    const raw = JSON.parse(localStorage.getItem(PREFS_KEY) || '{}');
    return { ...DEFAULT_PREFS, ...(raw && typeof raw === 'object' ? raw : {}) };
  } catch (_) {
    return { ...DEFAULT_PREFS };
  }
}

let state = {
  prefs: loadPrefs(),
  dataVersion: 0,          // bumps when the index changes, so views refetch
  health: null,            // last /api/health payload
  online: true,
  toasts: [],
  paletteOpen: false,
  dialog: null,            // { kind: 'shortcuts' | 'glossary' | 'copy', ... }
};
const listeners = new Set();

export const getState = () => state;

export function setState(patch) {
  const next = typeof patch === 'function' ? patch(state) : patch;
  state = { ...state, ...next };
  listeners.forEach(l => l());
}

export function setPref(key, value) {
  const prefs = { ...state.prefs, [key]: value };
  try { localStorage.setItem(PREFS_KEY, JSON.stringify(prefs)); } catch (_) { /* private mode: keep in memory */ }
  setState({ prefs });
  if (key === 'theme') applyTheme(value);
}

export function applyTheme(theme) {
  const root = document.documentElement;
  if (theme === 'light' || theme === 'dark') root.setAttribute('data-theme', theme);
  else root.removeAttribute('data-theme');
}

/** Subscribe a component to a slice of state; re-renders only when the slice changes (Object.is). */
export function useStore(selector) {
  const [, force] = useReducer(x => x + 1, 0);
  const sel = useRef(selector);
  sel.current = selector;
  const last = useRef(selector(state));
  last.current = selector(state);
  useEffect(() => {
    const onChange = () => {
      const v = sel.current(state);
      if (!Object.is(v, last.current)) { last.current = v; force(); }
    };
    listeners.add(onChange);
    return () => listeners.delete(onChange);
  }, []);
  return last.current;
}

let toastId = 0;
export function toast(message, ms = 2600) {
  const id = ++toastId;
  setState(s => ({ toasts: [...s.toasts, { id, message }] }));
  setTimeout(() => setState(s => ({ toasts: s.toasts.filter(t => t.id !== id) })), ms);
}

export const isProdOnly = () => state.prefs.scope !== 'all';
