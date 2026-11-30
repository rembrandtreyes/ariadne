// Blast radius as rings: hop 1 is direct callers, each ring further out is one more hop.
// Filled dots are production code, hollow dots are tests. A clear wedge at the top keeps ring labels legible.
import { html, useSize } from '../lib.js';
import { navigate, href } from '../router.js';
import { fmt } from '../format.js';

const PER_RING = 48;

export function Ripple({ blast, items, center, scope }) {
  const [ref, { width: W, height: H }] = useSize();
  const ready = W > 60 && H > 60;
  const all = scope === 'all';
  const depths = (blast.by_depth || []).map(d => d.depth).sort((a, b) => a - b);
  const maxD = Math.max(1, ...depths);
  const cx = W / 2, cy = H / 2 + 6, R = Math.min(W, H) / 2 - 30;
  const rr = k => R * (0.24 + 0.76 * (k / maxD));
  const rings = [];
  if (ready) {
    for (const d of blast.by_depth || []) {
      const at = (items || []).filter(b => b.depth === d.depth);
      const prod = at.filter(b => b.scope === 'prod');
      const test = at.filter(b => b.scope !== 'prod');
      let drawn;
      if (at.length <= PER_RING) drawn = [...prod, ...test];
      else { const np = Math.min(prod.length, Math.max(prod.length ? 1 : 0, Math.round((PER_RING * prod.length) / at.length))); drawn = [...prod.slice(0, np), ...test.slice(0, PER_RING - np)]; }
      const wedge = 0.7;
      const pts = drawn.map((b, i) => {
        const a = -Math.PI / 2 + wedge + ((i + 0.5) / drawn.length) * (Math.PI * 2 - wedge * 2);
        const jitter = drawn.length > 40 ? ((i % 3) - 1) * 5 : 0;
        return { b, x: cx + Math.cos(a) * (rr(d.depth) + jitter), y: cy + Math.sin(a) * (rr(d.depth) + jitter), test: b.scope !== 'prod' };
      });
      rings.push({ d, pts, truncated: drawn.length < d.total });
    }
  }
  const truncated = rings.some(r => r.truncated);
  const label = center.length > 26 ? center.split('::').pop() : center;
  return html`<div class="ripple" ref=${ref}>
    ${ready && html`<svg role="img" aria-label=${`Blast radius: ${blast.total} symbols within ${maxD} hops, ${blast.prod} of them production code.`}>
      ${[...depths].reverse().map(k => html`<circle cx=${cx} cy=${cy} r=${rr(k).toFixed(1)} fill=${k === 1 ? 'var(--tsoft)' : 'none'} fill-opacity=${k === 1 ? 0.5 : 0} stroke="var(--line)" />`)}
      ${rings.map(({ d, pts }) => pts.map(p => (p.test && !all
        ? html`<circle cx=${p.x.toFixed(1)} cy=${p.y.toFixed(1)} r="2.2" fill="none" stroke="var(--ink3)" stroke-opacity=".45" />`
        : html`<circle class="hit" cx=${p.x.toFixed(1)} cy=${p.y.toFixed(1)} r=${p.test ? 3 : 5} fill=${p.test ? 'none' : 'var(--thread)'} stroke=${p.test ? 'var(--ink3)' : 'var(--panel)'} stroke-width=${p.test ? 1 : 1.5} onClick=${() => navigate(href.symbol(p.b.id))}><title>${p.b.qualified_name || p.b.name} · ${p.b.file}</title></circle>`)))}
      ${rings.map(({ d }) => html`<text x=${cx} y=${(cy - rr(d.depth) - 7).toFixed(1)} text-anchor="middle">${d.depth} hop${d.depth > 1 ? 's' : ''} · ${all ? fmt(d.total) : `${fmt(d.prod)} of ${fmt(d.total)}`}</text>`)}
      <circle cx=${cx} cy=${cy} r="8" fill="var(--thread)" />
      <text class="lab" x=${cx} y=${cy + 26} text-anchor="middle">${label}</text>
    </svg>`}
    ${truncated && html`<p class="note sr">Up to ${PER_RING} symbols per ring are drawn, in proportion; ring labels count all of them.</p>`}
  </div>`;
}
