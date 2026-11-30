// Layered module map. Rows are dependency layers (calls flow downward). Edges that span several layers are
// routed through the gaps between blocks, so no line ever passes underneath a module it doesn't touch.
import { html, useSize, useState, useMemo } from '../lib.js';
import { fmt, kfmt } from '../format.js';

export function LayerMap({ arch, files, mode, selected, onSelect, showTests }) {
  const [ref, { width: Wraw, height: Hraw }] = useSize();
  const [hover, setHover] = useState(null);
  const W = Math.max(Wraw, 780), H = Math.max(Hraw, 520);
  const ready = Wraw > 40;

  const layout = useMemo(() => (ready ? computeLayout(arch, W, H, showTests) : null), [arch, W, H, showTests, ready]);
  if (!ready || !layout) return html`<div class="map" ref=${ref}></div>`;
  const { pos, layers, rowH, top, bh, gut, laneW, edges } = layout;

  const focus = hover || selected;
  const related = new Set(focus ? [focus] : []);
  if (focus) for (const e of arch.edges) { if (e.from === focus) related.add(e.to); if (e.to === focus) related.add(e.from); }

  const byModule = new Map();
  for (const f of files) { const list = byModule.get(f.module) || []; list.push(f); byModule.set(f.module, list); }
  const maxCommits = Math.max(1, ...files.map(f => f.commits));
  const maxCallers = Math.max(1, ...files.map(f => f.callers_prod));

  const testEdges = (arch.test_edges || []).filter(e => pos.has(e.to)).sort((a, b) => b.calls - a.calls);
  const tMax = Math.max(1, ...testEdges.map(e => e.calls));
  const tx = W - laneW + 6, tw = laneW - 22, ty = top + 8, th = H - top - 32;

  return html`<div class="map" ref=${ref}>
    <svg role="group" aria-label=${`Module map: ${arch.modules.length} modules in ${layers.length} layers. Use the Table view for a text version.`} class=${focus ? 'hl' : ''} onPointerLeave=${() => setHover(null)}>
      ${layers.map((L, ri) => html`
        ${ri > 0 && html`<line x1="0" x2=${W - laneW} y1=${top + ri * rowH} y2=${top + ri * rowH} stroke="var(--line)" />`}
        <text class="lay" x="0" y=${top + ri * rowH + rowH / 2 - 2}>L${L.index}</text>
        <text class="layn" x="0" y=${top + ri * rowH + rowH / 2 + 16}>${L.name}</text>`)}
      ${edges.map(e => {
        const into = focus && e.to === focus, out = focus && e.from === focus;
        return html`<path class=${`e ${e.kind}${e.calls < 2 ? ' weak' : ''}${into ? ' in' : ''}${out ? ' out' : ''}`} d=${e.d} stroke-width=${e.w} />`;
      })}
      ${[...pos.values()].map(p => {
        const m = p.m;
        const fs = (byModule.get(m.name) || []).slice().sort((a, b) => b.lines - a.lines);
        const total = fs.reduce((a, f) => a + f.lines, 0) || 1;
        let fx = p.x + 12;
        const sw = p.w - 24;
        const cells = fs.map(f => {
          const w = Math.max(1, (f.lines / total) * sw - 1.5);
          let fill = 'var(--line2)', op = 1;
          if (mode === 'commits') { fill = 'var(--thread)'; op = 0.12 + 0.88 * (f.commits / maxCommits); }
          if (mode === 'callers') { fill = f.risk >= 0.4 ? 'var(--red)' : 'var(--amber)'; op = 0.1 + 0.9 * Math.sqrt(f.callers_prod / maxCallers); }
          const x = fx; fx += w + 1.5;
          return html`<rect x=${x.toFixed(1)} y=${p.y + 46} width=${w.toFixed(1)} height="8" rx="1.5" fill=${fill} fill-opacity=${op.toFixed(2)}><title>${f.path}: ${f.commits} commits, ${f.callers_prod} production callers, ${f.lines} lines</title></rect>`;
        });
        const sub = p.w < 150 ? `${m.symbols} sym` : `${fmt(m.symbols)} sym · ${kfmt(m.lines)} lines`;
        return html`<g class=${`blk${m.name === selected ? ' sel' : ''}${related.has(m.name) ? ' rel' : ''}`} tabindex="0" role="button"
            aria-label=${`${m.name} module, layer ${m.layer}, ${m.symbols} symbols, ${m.calls_in} calls in, ${m.calls_out} calls out${m.in_cycle ? ', in a cycle' : ''}`}
            aria-pressed=${m.name === selected}
            onPointerEnter=${() => setHover(m.name)} onFocus=${() => setHover(m.name)} onBlur=${() => setHover(null)}
            onClick=${() => onSelect(m.name)} onKeyDown=${e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); onSelect(m.name); } }}>
          <rect class="b" x=${p.x.toFixed(1)} y=${p.y.toFixed(1)} width=${p.w.toFixed(1)} height=${bh} rx="8" />
          <text class="nm" x=${p.x + 12} y=${p.y + 22}>${m.name}/</text>
          <text x=${p.x + 12} y=${p.y + 39}>${sub}</text>
          ${m.in_cycle && html`<text x=${p.x + p.w - 10} y=${p.y + 22} text-anchor="end" style=${{ fill: 'var(--red)' }}>cycle</text>`}
          ${cells}
        </g>`;
      })}
      ${edges.map(e => {
        const on = focus && (e.to === focus || e.from === focus);
        return html`<text class=${`el${on ? ' on' : ''}`} x=${e.lx.toFixed(1)} y=${e.ly.toFixed(1)} text-anchor=${e.same ? 'middle' : 'start'}>${e.calls}</text>`;
      })}
      ${showTests && html`<g aria-label="Calls from tests">
        <rect x=${tx} y=${ty} width=${tw} height=${th} rx="8" fill="var(--panel)" stroke="var(--line2)" stroke-dasharray="4 3" />
        <text class="lab" x=${tx + 12} y=${ty + 24} style=${{ fontWeight: 500 }}>tests/</text>
        <text x=${tx + 12} y=${ty + 44}>calls into each module</text>
        <line x1=${tx + 12} x2=${tx + tw - 10} y1=${ty + 58} y2=${ty + 58} stroke="var(--line)" />
        ${testEdges.slice(0, Math.max(0, Math.floor((th - 80) / 34))).map((e, i) => {
          const yy = ty + 82 + i * 34;
          return html`<text class="lab" x=${tx + 12} y=${yy}>${e.to}/</text><text x=${tx + tw - 10} y=${yy} text-anchor="end">${fmt(e.calls)}</text>
            <rect x=${tx + 12} y=${yy + 7} width=${tw - 24} height="4" rx="2" fill="var(--sunk)" /><rect x=${tx + 12} y=${yy + 7} width=${((tw - 24) * e.calls / tMax).toFixed(1)} height="4" rx="2" fill="var(--ink3)" />`;
        })}
      </g>`}
    </svg>
  </div>`;
}

function computeLayout(arch, W, H, showTests) {
  const laneW = showTests && (arch.test_edges || []).length ? 160 : 0;
  const gut = 110, padR = 16 + laneW, top = 16, bot = 16, bh = 64, gap = 18;
  const layers = arch.layers.length ? arch.layers : [{ index: 0, name: 'Foundation' }];
  const rowH = Math.max(96, (H - top - bot) / layers.length);
  const byName = new Map(arch.modules.map(m => [m.name, m]));
  const edgesIn = arch.edges.filter(e => byName.has(e.from) && byName.has(e.to));
  const avail = W - gut - padR;
  const pos = new Map();
  layers.forEach((L, ri) => {
    const row = arch.modules.filter(m => m.layer === L.index);
    if (ri === 0) row.sort((a, b) => b.symbols - a.symbols || a.name.localeCompare(b.name));
    else {
      const bary = m => {
        let sx = 0, sw = 0;
        for (const e of edgesIn) {
          const o = e.to === m.name ? e.from : e.from === m.name ? e.to : null;
          if (o && pos.has(o)) { const p = pos.get(o); sx += (p.x + p.w / 2) * e.calls; sw += e.calls; }
        }
        return sw ? sx / sw : 1e9;
      };
      row.sort((a, b) => bary(a) - bary(b) || a.name.localeCompare(b.name));
    }
    const raw = row.map(m => Math.sqrt(Math.max(1, m.lines)));
    const k = (avail - gap * (row.length - 1)) / Math.max(1, raw.reduce((a, b) => a + b, 0));
    let ws = raw.map(r => Math.min(280, Math.max(124, r * k)));
    const sum = ws.reduce((a, b) => a + b, 0) + gap * (row.length - 1);
    if (sum > avail) { const f = (avail - gap * (row.length - 1)) / ws.reduce((a, b) => a + b, 0); ws = ws.map(w => Math.max(60, w * f)); }
    let x = gut + Math.max(0, (avail - (ws.reduce((a, b) => a + b, 0) + gap * (row.length - 1))) / 2);
    const y = top + ri * rowH + (rowH - bh) / 2;
    row.forEach((m, i) => { pos.set(m.name, { x, y, w: ws[i], h: bh, m }); x += ws[i] + gap; });
  });

  const outP = new Map(), inP = new Map();
  for (const e of edgesIn) {
    if (!outP.has(e.from)) outP.set(e.from, []); outP.get(e.from).push(e);
    if (!inP.has(e.to)) inP.set(e.to, []); inP.get(e.to).push(e);
  }
  const cxOf = n => pos.get(n).x + pos.get(n).w / 2;
  const port = (name, e, map, other) => {
    const list = map.get(name).slice().sort((a, b) => cxOf(a[other]) - cxOf(b[other]));
    const p = pos.get(name);
    return p.x + 14 + (p.w - 28) * ((list.indexOf(e) + 1) / (list.length + 1));
  };
  const rowOf = idx => layers.findIndex(l => l.index === idx);
  const gapUse = new Map();
  const edges = [];
  for (const e of [...edgesIn].sort((a, b) => b.calls - a.calls)) {
    const a = pos.get(e.from), b = pos.get(e.to);
    if (!a || !b) continue;
    const w = (1 + Math.log2(Math.max(1, e.calls)) * 0.75).toFixed(2);
    let d, lx, ly, same = false;
    const ra = rowOf(a.m.layer), rb = rowOf(b.m.layer);
    if (ra === rb || rb < ra) {
      // Same row, or pointing up: draw an arc above the source.
      same = true;
      const dir = a.x < b.x ? 1 : -1;
      const x1 = a.x + a.w / 2 + dir * 20, x2 = b.x + b.w / 2 - dir * 20;
      const y1 = a.y, y2 = b.y, lift = (dir > 0 ? 34 : 56) + Math.abs(y1 - y2) * 0.1;
      const yy = Math.min(y1, y2);
      d = `M${x1.toFixed(1)} ${y1} C${x1.toFixed(1)} ${yy - lift} ${x2.toFixed(1)} ${yy - lift} ${x2.toFixed(1)} ${y2}`;
      lx = (x1 + x2) / 2; ly = yy - lift * 0.75 - 4;
    } else {
      const x1 = port(e.from, e, outP, 'to'), y1 = a.y + a.h, x2 = port(e.to, e, inP, 'from'), y2 = b.y;
      const wps = [];
      for (let ri = ra + 1; ri < rb; ri++) {
        const L = layers[ri];
        const rt = top + ri * rowH + (rowH - bh) / 2, rbm = rt + bh;
        const blks = [...pos.values()].filter(q => q.m.layer === L.index).sort((u, v) => u.x - v.x);
        const gaps = []; let g0 = gut;
        for (const q of blks) { gaps.push([g0, q.x]); g0 = q.x + q.w; }
        gaps.push([g0, W - padR]);
        const want = x1 + (x2 - x1) * ((rt - y1) / (y2 - y1));
        let best = 0, bd = Infinity;
        gaps.forEach(([s, t], gi) => { if (t - s < 10) return; const c = Math.min(Math.max(want, s + 8), t - 8); if (Math.abs(c - want) < bd) { bd = Math.abs(c - want); best = gi; } });
        const [s, t] = gaps[best];
        const key = `${ri}:${best}`, used = gapUse.get(key) || 0;
        gapUse.set(key, used + 1);
        const gx = Math.min(Math.max(Math.min(Math.max(want, s + 10), t - 10) + (used % 2 ? 1 : -1) * Math.ceil(used / 2) * 7, s + 4), t - 4);
        wps.push([gx, rt - 6, rbm + 6]);
      }
      let cx0 = x1, cy0 = y1;
      d = `M${x1.toFixed(1)} ${y1}`;
      const seg = (tx, ty) => { const dy = (ty - cy0) / 2; d += ` C${cx0.toFixed(1)} ${(cy0 + dy).toFixed(1)} ${tx.toFixed(1)} ${(ty - dy).toFixed(1)} ${tx.toFixed(1)} ${ty.toFixed(1)}`; };
      for (const [gx, t, bb] of wps) { seg(gx, t); d += ` L${gx.toFixed(1)} ${bb.toFixed(1)}`; cx0 = gx; cy0 = bb; }
      seg(x2, y2);
      lx = x2 + 8; ly = y2 - 8;
    }
    edges.push({ ...e, d, w, lx, ly, same });
  }
  return { pos, layers, rowH, top, bh, gut, laneW, edges };
}
