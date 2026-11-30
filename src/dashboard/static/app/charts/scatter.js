// Change frequency (x) against reach (y), one dot per file. The shaded corner is everything at or above
// the hotspot threshold; the curve is the exact iso-risk line, not an approximation.
import { html, useSize, useState } from '../lib.js';
import { navigate, href } from '../router.js';
import { fmt, lastTwo } from '../format.js';

export function HotspotScatter({ files, max, threshold, scope, selected }) {
  const [ref, { width: W, height: H }] = useSize();
  const [hover, setHover] = useState(null);
  const all = scope === 'all';
  const pts = files;
  const callers = f => (all ? f.callers_prod + f.callers_test : f.callers_prod);
  const maxC = Math.max(1, max.commits);
  const maxY = Math.max(1, all ? Math.max(...pts.map(callers), 1) : max.callers_prod);
  const m = { l: 54, r: 24, t: 40, b: 44 };
  const xMax = Math.max(2, Math.ceil((maxC + 1) / 2) * 2);
  const X = v => m.l + (v / xMax) * (W - m.l - m.r);
  const Y = v => H - m.b - Math.sqrt(Math.max(0, v) / maxY) * (H - m.t - m.b);
  const r = f => 3 + Math.sqrt(Math.max(1, f.lines)) / 6;
  const ready = W > 40 && H > 40;

  const iso = k => {
    if (all || max.callers_prod === 0) return '';
    let d = '';
    for (let i = 0; i <= 64; i++) {
      const c = k * maxC + ((xMax - k * maxC) * i) / 64;
      if (c <= 0) continue;
      const sq = (k * maxC) / c;
      const fin = sq * sq * max.callers_prod;
      if (fin > maxY * 1.02) continue;
      d += `${d ? 'L' : 'M'}${X(c).toFixed(1)} ${Y(fin).toFixed(1)}`;
    }
    return d;
  };
  const boundary = ready ? iso(threshold) : '';
  const soft = ready ? iso(threshold / 2) : '';
  const xt = []; for (let v = 0; v <= xMax; v += W < 520 ? Math.max(2, Math.ceil(xMax / 6 / 2) * 2) : Math.max(1, Math.ceil(xMax / 10))) xt.push(v);
  const yt = [0, 5, 10, 25, 50, 100, 200, 500, 1000, 2000, 5000].filter(v => v <= maxY).filter((v, i, a) => a.length <= 7 || i % 2 === 0 || v === a[a.length - 1]);
  const endF = Math.pow((threshold * maxC) / xMax, 2) * max.callers_prod;

  // Direct labels for the riskiest files, nudged apart when they collide.
  const labels = [];
  if (ready) {
    const boxes = [];
    for (const f of [...pts].sort((a, b) => b.risk - a.risk).slice(0, W < 520 ? 3 : 6)) {
      const cx = X(f.commits), cy = Y(callers(f)), rr = r(f), t = lastTwo(f.path), tw = t.length * 7.9;
      const left = cx + rr + 6 + tw > W - m.r;
      const x = left ? cx - rr - 6 : cx + rr + 6;
      let y = cy + 4;
      for (let k = 0; k < 4; k++) {
        const bx = left ? x - tw : x;
        const hit = boxes.find(b => bx < b.x + b.w && bx + tw > b.x && Math.abs(y - b.y) < 15);
        if (!hit) break;
        y = hit.y + (y >= hit.y ? 16 : -16);
      }
      boxes.push({ x: left ? x - tw : x, y, w: tw });
      labels.push({ f, x, y, left, t });
    }
  }
  const tip = hover && ready ? { x: Math.min(Math.max(X(hover.commits), 150), W - 150), y: Y(callers(hover)) - r(hover) } : null;
  const summary = `Scatter chart of ${pts.length} files by commits and ${all ? 'callers' : 'production callers'}. ${pts.filter(f => f.risk >= threshold).length} at or above the hotspot threshold.`;
  return html`<div class="chart" ref=${ref}>
    ${ready && html`<svg role="img" aria-label=${summary} onPointerLeave=${() => setHover(null)}>
      ${boundary && html`<path d=${`${boundary} L${X(xMax)} ${Y(maxY)} L${X(threshold * maxC)} ${Y(maxY)} Z`} fill="var(--rsoft)" />`}
      ${boundary && html`<path d=${boundary} fill="none" stroke="var(--red)" stroke-width="1" stroke-dasharray="4 3" opacity=".7" />`}
      ${soft && html`<path d=${soft} fill="none" stroke="var(--line2)" stroke-dasharray="4 3" />`}
      ${yt.map(v => html`<line x1=${m.l} x2=${W - m.r} y1=${Y(v)} y2=${Y(v)} stroke="var(--line)" /><text x=${m.l - 8} y=${Y(v) + 4} text-anchor="end">${fmt(v)}</text>`)}
      ${xt.map(v => html`<text x=${X(v)} y=${H - m.b + 20} text-anchor="middle">${v}</text>`)}
      <line x1=${m.l} x2=${W - m.r} y1=${H - m.b} y2=${H - m.b} stroke="var(--line2)" />
      <text x=${W - m.r} y=${H - 6} text-anchor="end">commits that touched the file →</text>
      <text x=${m.l} y=${m.t - 22}>↑ ${all ? 'callers, tests included' : 'production callers'} (square-root scale)</text>
      ${boundary && html`<text x=${W - m.r - 2} y=${(Y(endF) + 18).toFixed(1)} text-anchor="end" style=${{ fill: 'var(--red)' }}>hotspot (risk ≥ ${threshold})</text>`}
      ${[...pts].sort((a, b) => b.lines - a.lines).map(f => {
        const hot = f.risk >= threshold, tst = f.scope !== 'prod', sel = f.path === selected;
        return html`<circle class="hit" cx=${X(f.commits).toFixed(1)} cy=${Y(callers(f)).toFixed(1)} r=${r(f).toFixed(1)}
          fill=${hot ? 'var(--red)' : tst ? 'none' : 'var(--ink3)'} fill-opacity=${hot ? 0.85 : 0.32}
          stroke=${sel ? 'var(--thread)' : hot ? 'var(--red)' : 'var(--ink3)'} stroke-width=${sel ? 2.5 : 1} stroke-opacity=${sel ? 1 : 0.6}
          onPointerEnter=${() => setHover(f)} onClick=${() => navigate(href.file(f.path))} />`;
      })}
      ${labels.map(l => html`<text class=${`lab hit${l.f.risk >= threshold ? ' hot' : ''}`} x=${l.x.toFixed(1)} y=${l.y.toFixed(1)} text-anchor=${l.left ? 'end' : 'start'} onClick=${() => navigate(href.file(l.f.path))}>${l.t}</text>`)}
    </svg>`}
    ${tip && html`<div class="ctip" style=${{ left: `${tip.x}px`, top: `${tip.y}px` }}><b>${hover.path}</b>${fmt(hover.commits)} commits · ${fmt(hover.callers_prod)} production callers${hover.callers_test ? ` (+${fmt(hover.callers_test)} from tests)` : ''}<br />${fmt(hover.lines)} lines · ${fmt(hover.symbols)} symbols · risk ${hover.risk.toFixed(2)}</div>`}
  </div>`;
}
