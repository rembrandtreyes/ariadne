// The thread: every place you visit becomes a knot you can return to, and the whole trail can be
// handed to an AI agent as Markdown. Persisted per browser tab (sessionStorage).
import { getState, setState, useStore } from './store.js';

const KEY = 'ariadne.thread.v1';
const MAX = 16;

function load() {
  try { const v = JSON.parse(sessionStorage.getItem(KEY) || '[]'); return Array.isArray(v) ? v.slice(-MAX) : []; } catch (_) { return []; }
}
function save(knots) {
  try { sessionStorage.setItem(KEY, JSON.stringify(knots)); } catch (_) { /* fine: thread is a convenience */ }
}

setState({ thread: load() });

export function defaultLabel(route) {
  if (route.sel) return route.sel.kind === 'module' ? `${route.sel.id}/` : route.sel.id.split('/').pop();
  switch (route.view) {
    case 'symbol': return `symbol ${route.segs[1] || ''}`.trim();
    case 'impact': return route.segs[1] ? `plan ${route.segs[1]}` : 'impact';
    case 'health': return route.segs[1] ? `health · ${route.segs[1]}` : 'health';
    case 'map': return 'map';
    case 'notfound': return 'not found';
    default: return 'overview';
  }
}

/** Record a visit. Revisiting moves the knot to the end instead of duplicating it. */
export function visit(route) {
  const href = route.raw;
  const knots = getState().thread;
  const existing = knots.find(k => k.href === href);
  const rest = knots.filter(k => k.href !== href);
  const knot = existing || { href, label: defaultLabel(route), facts: '' };
  const next = [...rest, knot].slice(-MAX);
  save(next);
  setState({ thread: next });
}

/** Views call this once their data loads, to give the knot a real name and the facts an agent needs. */
export function noteKnot(href, { label, facts }) {
  const knots = getState().thread;
  let changed = false;
  const next = knots.map(k => {
    if (k.href !== href) return k;
    if (k.label === label && k.facts === facts) return k;
    changed = true;
    return { ...k, label: label || k.label, facts: facts ?? k.facts };
  });
  if (changed) { save(next); setState({ thread: next }); }
}

export function clearThread() { save([]); setState({ thread: [] }); }

export const useThread = () => useStore(s => s.thread);

export function threadMarkdown(repo) {
  const knots = getState().thread;
  const lines = ['# Investigation thread (from Ariadne)', ''];
  if (repo) lines.push(`Repository: ${repo}`, '');
  knots.forEach((k, i) => lines.push(`${i + 1}. ${k.label}${k.facts ? ` | ${k.facts}` : ''}`));
  lines.push('', 'Ask Ariadne\'s MCP tools (blast_radius, propose_edit_plan, get_dependents) for more detail on any of these.');
  return lines.join('\n');
}
