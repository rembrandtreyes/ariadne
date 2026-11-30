// Formatting helpers. Numbers are always grouped; plurals are always right.
export const fmt = n => (n == null || Number.isNaN(n) ? '–' : Number(n).toLocaleString('en-US'));
export const pct = (x, d = 0) => (x == null ? '–' : `${(x * 100).toFixed(d)}%`);
export const kfmt = n => (n >= 10000 ? `${Math.round(n / 1000)}k` : n >= 1000 ? `${(n / 1000).toFixed(1).replace(/\.0$/, '')}k` : String(n ?? '–'));
export function plural(n, one, many) { return `${fmt(n)} ${n === 1 ? one : (many || `${one}s`)}`; }
export function splitPath(p = '') { const i = p.lastIndexOf('/'); return { dir: p.slice(0, i + 1), base: p.slice(i + 1) }; }
export const shortPath = (p = '') => p.replace(/^(src|lib|app|pkg|internal|source)\//, '');
export const lastTwo = (p = '') => p.split('/').slice(-2).join('/');
export function relTime(iso) {
  if (!iso) return null;
  const t = Date.parse(iso);
  if (Number.isNaN(t)) return null;
  const s = Math.round((Date.now() - t) / 1000);
  if (s < 45) return 'just now';
  const m = Math.round(s / 60); if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60); if (h < 24) return `${h} h ago`;
  const d = Math.round(h / 24); return d < 30 ? `${d} d ago` : new Date(t).toISOString().slice(0, 10);
}
export const NUMBER_WORDS = ['No', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine', 'Ten'];
export const countWord = n => NUMBER_WORDS[n] || fmt(n);
export function langOf(file = '') {
  const ext = file.split('.').pop().toLowerCase();
  return { rs: 'rust', js: 'js', mjs: 'js', cjs: 'js', jsx: 'js', ts: 'js', tsx: 'js', py: 'python', go: 'go', java: 'java', cs: 'csharp', rb: 'ruby', php: 'php' }[ext] || 'js';
}
