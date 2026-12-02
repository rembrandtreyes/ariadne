// Layered module layout: rows are Ariadne's dependency layers (top = entry points). Within a row, modules
// are ordered by the barycentre of what they connect to, to reduce crossings. Edges that skip layers are
// routed through the free gaps of the rows in between, so no line passes underneath a module it doesn't touch.
import type { ArchEdge, Architecture } from '../api';

export type Box = { x: number; y: number; w: number; h: number };
export type RoutedEdge = ArchEdge & { d: string; label: { x: number; y: number } };
export type Layout = { boxes: Map<string, Box>; rows: { index: number; name: string; y: number; h: number }[]; edges: RoutedEdge[]; width: number; height: number };

export function layeredLayout(arch: Architecture, width = 1500, rowH = 150, boxH = 92, widthOf?: (m: Architecture['modules'][number]) => number): Layout {
  const gut = 40, gap = 28;
  const layers = arch.layers.length ? arch.layers : [{ index: 0, name: 'Foundation' }];
  const height = layers.length * rowH + 40;
  const boxes = new Map<string, Box>();
  const avail = width - gut * 2;
  const edges = arch.edges.filter(e => e.from !== e.to);
  layers.forEach((L, ri) => {
    const row = arch.modules.filter(m => m.layer === L.index);
    if (ri === 0) row.sort((a, b) => b.symbols - a.symbols || a.name.localeCompare(b.name));
    else {
      const bary = (name: string) => {
        let sx = 0, sw = 0;
        for (const e of edges) {
          const o = e.to === name ? e.from : e.from === name ? e.to : null;
          const b = o ? boxes.get(o) : undefined;
          if (b) { sx += (b.x + b.w / 2) * e.calls; sw += e.calls; }
        }
        return sw ? sx / sw : Number.MAX_VALUE;
      };
      row.sort((a, b) => bary(a.name) - bary(b.name) || a.name.localeCompare(b.name));
    }
    const raw = row.map(m => Math.sqrt(Math.max(1, m.lines)));
    const k = (avail - gap * (row.length - 1)) / Math.max(1, raw.reduce((a, b) => a + b, 0));
    let ws = widthOf ? row.map(widthOf) : raw.map(r => Math.min(300, Math.max(170, r * k)));
    const sum = ws.reduce((a, b) => a + b, 0) + gap * (row.length - 1);
    if (sum > avail) { const f = (avail - gap * (row.length - 1)) / ws.reduce((a, b) => a + b, 0); ws = ws.map(w => Math.max(110, w * f)); }
    let x = gut + Math.max(0, (avail - (ws.reduce((a, b) => a + b, 0) + gap * (row.length - 1))) / 2);
    const y = 20 + ri * rowH + (rowH - boxH) / 2;
    row.forEach((m, i) => { const w = ws[i] ?? 170; boxes.set(m.name, { x, y, w, h: boxH }); x += w + gap; });
  });
  const rowOf = new Map(arch.modules.map(m => [m.name, layers.findIndex(l => l.index === m.layer)]));
  const outs = new Map<string, ArchEdge[]>(), ins = new Map<string, ArchEdge[]>();
  for (const e of edges) { (outs.get(e.from) ?? outs.set(e.from, []).get(e.from)!).push(e); (ins.get(e.to) ?? ins.set(e.to, []).get(e.to)!).push(e); }
  const cx = (n: string) => { const b = boxes.get(n)!; return b.x + b.w / 2; };
  const port = (name: string, e: ArchEdge, map: Map<string, ArchEdge[]>, other: 'from' | 'to') => {
    const list = (map.get(name) ?? []).slice().sort((a, b) => cx(a[other]) - cx(b[other]));
    const b = boxes.get(name)!;
    return b.x + 16 + (b.w - 32) * ((list.indexOf(e) + 1) / (list.length + 1));
  };
  const gapUse = new Map<string, number>();
  const routed: RoutedEdge[] = [];
  for (const e of [...edges].sort((a, b) => b.calls - a.calls)) {
    const a = boxes.get(e.from), b = boxes.get(e.to);
    const ra = rowOf.get(e.from) ?? 0, rb = rowOf.get(e.to) ?? 0;
    if (!a || !b) continue;
    if (rb <= ra) {
      // Same row or upward: an arc over the top of both boxes.
      const dir = a.x < b.x ? 1 : -1;
      const x1 = a.x + a.w / 2 + dir * 22, x2 = b.x + b.w / 2 - dir * 22, y1 = a.y, y2 = b.y;
      const top = Math.min(y1, y2) - (dir > 0 ? 34 : 54) - Math.abs(y1 - y2) * 0.15;
      routed.push({ ...e, d: `M${x1},${y1} C${x1},${top} ${x2},${top} ${x2},${y2}`, label: { x: (x1 + x2) / 2, y: top + 8 } });
      continue;
    }
    const x1 = port(e.from, e, outs, 'to'), y1 = a.y + a.h, x2 = port(e.to, e, ins, 'from'), y2 = b.y;
    const wps: [number, number, number][] = [];
    for (let ri = ra + 1; ri < rb; ri++) {
      const L = layers[ri];
      if (!L) continue;
      const rt = 20 + ri * rowH + (rowH - boxH) / 2, rbm = rt + boxH;
      const blks = [...boxes.entries()].filter(([n]) => rowOf.get(n) === ri).map(([, bx]) => bx).sort((p, q) => p.x - q.x);
      const gaps: [number, number][] = []; let g0 = 0;
      for (const q of blks) { gaps.push([g0, q.x]); g0 = q.x + q.w; }
      gaps.push([g0, width]);
      const want = x1 + (x2 - x1) * ((rt - y1) / (y2 - y1));
      let best = 0, bd = Infinity;
      gaps.forEach(([s, t], gi) => { if (t - s < 12) return; const c = Math.min(Math.max(want, s + 8), t - 8); if (Math.abs(c - want) < bd) { bd = Math.abs(c - want); best = gi; } });
      const [s, t] = gaps[best] ?? [0, width];
      const key = `${ri}:${best}`, used = gapUse.get(key) ?? 0;
      gapUse.set(key, used + 1);
      const gx = Math.min(Math.max(Math.min(Math.max(want, s + 12), t - 12) + (used % 2 ? 1 : -1) * Math.ceil(used / 2) * 8, s + 4), t - 4);
      wps.push([gx, rt - 8, rbm + 8]);
    }
    let cx0 = x1, cy0 = y1, d = `M${x1},${y1}`;
    const seg = (tx: number, ty: number) => { const dy = (ty - cy0) / 2; d += ` C${cx0},${cy0 + dy} ${tx},${ty - dy} ${tx},${ty}`; };
    for (const [gx, t, bb] of wps) { seg(gx, t); d += ` L${gx},${bb}`; cx0 = gx; cy0 = bb; }
    seg(x2, y2);
    routed.push({ ...e, d, label: { x: x2, y: y2 - 12 } });
  }
  const rows = layers.map((L, ri) => ({ index: L.index, name: L.name, y: 20 + ri * rowH, h: rowH }));
  return { boxes, rows, edges: routed, width, height };
}
