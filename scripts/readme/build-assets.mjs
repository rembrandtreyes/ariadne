#!/usr/bin/env node
// Builds the animated SVGs the README shows, into docs/assets/readme/.
//
//     node scripts/readme/build-assets.mjs
//
// No dependencies. Every animation is CSS inside the SVG, so it plays where
// GitHub shows the file as an image, needs no third-party service, and stops
// for readers who ask for reduced motion. Numbers and terminal text live in
// this file: change them here and rerun, never edit the SVGs by hand.
//
// One rule keeps them robust: the still frame is the whole picture. Base
// styles show every word and node, so a renderer that does not animate, a
// reader who asked for less motion, or an image first painted mid-scroll
// sees it complete; and each loop starts (by a negative delay) at the
// moment its picture is finished. Only decoration starts out hidden.
//
// The terminal text is what `ariadne check` printed on a three-file Python
// repository (billing/tax.py, billing/report.py, tests/test_report.py) with
// `tax_for` renamed to `compute_tax` in its definition only, then with the
// caller fixed. The blast-radius graph is `ariadne blast-radius plural
// --depth 2` on this repository.

import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const OUT = join(ROOT, 'docs', 'assets', 'readme');

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

const SANS = "-apple-system,BlinkMacSystemFont,'Segoe UI','Noto Sans',Helvetica,Arial,sans-serif";
const MONO = "ui-monospace,SFMono-Regular,'SF Mono',Menlo,Consolas,'Liberation Mono',monospace";
const SERIF = "'Iowan Old Style','Palatino Linotype',Palatino,'Book Antiqua',Georgia,serif";

const THEMES = {
  dark: {
    bg: '#0A0D12', panel: '#10141B', card: '#131922', border: '#1F2732',
    wall: '#2B3441', wallSoft: '#1A2029', grid: '#151B23',
    text: '#E6E8EC', muted: '#8A919E', faint: '#4E5562',
    gold: '#D4A853', goldHi: '#F6D78E', goldSoft: 'rgba(212,168,83,0.14)',
    red: '#F87171', orange: '#FB923C', yellow: '#FACC15', green: '#4ADE80', blue: '#60A5FA',
    redSoft: 'rgba(248,113,113,0.12)', orangeSoft: 'rgba(251,146,60,0.12)', greenSoft: 'rgba(74,222,128,0.12)',
  },
  light: {
    bg: '#FBFAF6', panel: '#F5F2EA', card: '#FFFFFF', border: '#E6E0D4',
    wall: '#CBC2B0', wallSoft: '#E9E4D9', grid: '#EFEBE2',
    text: '#1F2328', muted: '#57606A', faint: '#9AA1A9',
    gold: '#A87527', goldHi: '#D9A441', goldSoft: 'rgba(168,117,39,0.10)',
    red: '#D93636', orange: '#DD6B20', yellow: '#B7860B', green: '#1A8F47', blue: '#2563EB',
    redSoft: 'rgba(217,54,54,0.08)', orangeSoft: 'rgba(221,107,32,0.09)', greenSoft: 'rgba(26,143,71,0.09)',
  },
};

// The terminal is dark in both themes, as terminals are.
const TERM = {
  bg: '#0B0F14', bar: '#121821', border: '#222B37',
  text: '#D7DBE0', dim: '#5B6473', faint: '#3A4250',
  gold: '#E2B865', blue: '#7CB7FF', cyan: '#67E8F9', red: '#FF7B7B', green: '#5EE08F', yellow: '#F5D061',
};

const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const n3 = (x) => +x.toFixed(3);
const pct = (t, T) => `${n3(Math.min(100, Math.max(0, (t / T) * 100)))}%`;

/** `@keyframes` over a cycle of T seconds, from [seconds, css] stops. */
function keyframes(name, T, stops) {
  return `@keyframes ${name}{${stops.map(([t, css]) => `${pct(t, T)}{${css}}`).join('')}}`;
}

/** Opacity 0, then 1 from `on` until `off`, inside a cycle of T seconds. */
function showBetween(name, T, on, off, fade = 0.25) {
  return keyframes(name, T, [
    [0, 'opacity:0'],
    [on, 'opacity:0'],
    [on + fade, 'opacity:1'],
    [off, 'opacity:1'],
    [off + fade, 'opacity:0'],
    [T, 'opacity:0'],
  ]);
}

function svg({ w, h, title, desc, css, body }) {
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}" role="img" aria-labelledby="t d" xml:space="preserve">
<title id="t">${esc(title)}</title>
<desc id="d">${esc(desc)}</desc>
<style>
text{white-space:pre}.sans{font-family:${SANS}}.mono{font-family:${MONO}}.serif{font-family:${SERIF}}
.pivot{transform-box:fill-box;transform-origin:center}
${css}
@media (prefers-reduced-motion:reduce){*{animation:none!important}.rm-hide{display:none}}
</style>
${body}
</svg>
`;
}


// ---------------------------------------------------------------------------
// Hero: the wordmark, and a thread drawn through a labyrinth
// ---------------------------------------------------------------------------

function hero(theme, narrow = false) {
  const p = THEMES[theme];
  // The wide hero sets the wordmark beside the labyrinth; the narrow one, for
  // phones, stacks them and turns the labyrinth so the thread enters from above.
  const lay = narrow
    ? {
      W: 460, H: 654, cx: 230, cy: 372, s: 0.74, rot: 90, wall: 2.4, core: 10,
      eyebrow: [26, 64, 12, 2.6], word: [20, 146, 88], tag1: [26, 550, 22], tag2: [26, 580, 17.5],
      chips: [24, 598, 13, 7.8, 32, 8], grad: [26, 170, 460, 520],
      lead: (line, cubic, entry) => { line([26, 170], [198, 170]); cubic([198, 170], [222, 170], [230, 178], [230, 202]); line([230, 202], entry); },
      start: [26, 170],
    }
    : {
      W: 1280, H: 440, cx: 1010, cy: 220, s: 1, rot: 0, wall: 3, core: 12,
      eyebrow: [94, 128, 15, 3.5], word: [86, 222, 112], tag1: [92, 284, 26], tag2: [92, 316, 21],
      chips: [92, 330, 15, 9, 34, 10], grad: [92, 0, 1180, 0],
      lead: (line, cubic, entry) => { line([92, 240], [600, 240]); cubic([600, 240], [700, 240], [720, 220], [800, 220]); line([800, 220], entry); },
      start: [92, 240],
    };
  const { W, H, cx, cy } = lay;
  const T = 10;
  const rings = [36, 64, 92, 120, 148, 176].map((r) => r * lay.s);
  const gaps = [200, 15, 250, 110, 330, 180]; // the opening in each ring, degrees clockwise from east
  const turn = [+1, -1, +1, -1, +1]; // which way the thread runs in corridor i, between ring i and i+1
  const gapPx = 26 * Math.max(lay.s, 0.85);
  const rad = (d) => ((d + lay.rot) * Math.PI) / 180;
  const at = (r, d) => [cx + r * Math.cos(rad(d)), cy + r * Math.sin(rad(d))];
  const corridor = (i) => (rings[i] + rings[i + 1]) / 2;
  const sweep = (a, b, dir) => (dir > 0 ? (((b - a) % 360) + 360) % 360 : -((((a - b) % 360) + 360) % 360));

  // The thread as segments, each with a length and a point at fraction u.
  const segs = [];
  const line = (a, b) => segs.push({
    len: Math.hypot(b[0] - a[0], b[1] - a[1]),
    at: (u) => [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u],
    d: `L${n3(b[0])} ${n3(b[1])}`,
  });
  const cubic = (a, c1, c2, b) => {
    const f = (u) => {
      const v = 1 - u;
      return [
        v * v * v * a[0] + 3 * v * v * u * c1[0] + 3 * v * u * u * c2[0] + u * u * u * b[0],
        v * v * v * a[1] + 3 * v * v * u * c1[1] + 3 * v * u * u * c2[1] + u * u * u * b[1],
      ];
    };
    let len = 0, prev = a;
    for (let k = 1; k <= 200; k++) { const q = f(k / 200); len += Math.hypot(q[0] - prev[0], q[1] - prev[1]); prev = q; }
    segs.push({ len, at: f, d: `C${c1.join(' ')} ${c2.join(' ')} ${n3(b[0])} ${n3(b[1])}` });
  };
  const arc = (r, a, b, dir) => {
    const delta = sweep(a, b, dir);
    const end = at(r, b);
    segs.push({
      len: Math.abs(rad(delta)) * r,
      at: (u) => at(r, a + delta * u),
      d: `A${n3(r)} ${n3(r)} 0 ${Math.abs(delta) > 180 ? 1 : 0} ${delta > 0 ? 1 : 0} ${n3(end[0])} ${n3(end[1])}`,
    });
  };

  const start = lay.start;
  const entry = at(corridor(4), 180);
  lay.lead(line, cubic, entry);
  const lengthSoFar = () => segs.reduce((s, g) => s + g.len, 0);
  // Doors are the openings the thread passes, with the length along the
  // thread at which it reaches each. The outer one is on the run in.
  const doors = [[...at(rings[5], 180), lengthSoFar() - (rings[5] - corridor(4))]];
  for (let i = 4; i >= 0; i--) {
    arc(corridor(i), gaps[i + 1], gaps[i], turn[i]);
    const from = at(corridor(i), gaps[i]);
    const to = i > 0 ? at(corridor(i - 1), gaps[i]) : at(lay.core + 1, gaps[i]);
    const before = lengthSoFar();
    line(from, to);
    doors.push([...at(rings[i], gaps[i]), before + (corridor(i) - rings[i])]);
  }
  const L = lengthSoFar();
  const d = `M${start.join(' ')} ${segs.map((s) => s.d).join(' ')}`;

  const drawOn = 0.6, drawOff = 6.4, fadeOut = 8.7;
  const S = drawOff + 0.05; // the loop starts with the thread drawn
  const tAt = (len) => drawOn + (len / L) * (drawOff - drawOn);
  const pointAt = (len) => {
    let acc = 0;
    for (const s of segs) {
      if (acc + s.len >= len) return s.at((len - acc) / s.len);
      acc += s.len;
    }
    return segs[segs.length - 1].at(1);
  };

  // Walls: each ring with its opening, and radial walls in the parts of each
  // corridor the thread does not run through.
  const walls = [];
  rings.forEach((r, i) => {
    const h = ((gapPx / 2) / r) * (180 / Math.PI);
    const a = gaps[i] + h, b = gaps[i] - h + 360;
    const s = at(r, a), e = at(r, b);
    walls.push(`<path d="M${n3(s[0])} ${n3(s[1])}A${n3(r)} ${n3(r)} 0 1 1 ${n3(e[0])} ${n3(e[1])}"/>`);
  });
  for (let i = 0; i < 5; i++) {
    const a = gaps[i + 1], delta = sweep(a, gaps[i], turn[i]);
    const rest = 360 - Math.abs(delta);
    const marks = rest > 200 ? [0.3, 0.7] : [0.5];
    for (const m of marks) {
      const ang = gaps[i] + turn[i] * rest * m;
      const s = at(rings[i], ang), e = at(rings[i + 1], ang);
      walls.push(`<path d="M${n3(s[0])} ${n3(s[1])}L${n3(e[0])} ${n3(e[1])}"/>`);
    }
  }

  // The spark at the head of the thread, sampled along the path.
  const samples = 120;
  const spark = [[0, `opacity:0;transform:translate(${start[0]}px,${start[1]}px)`], [drawOn - 0.01, `opacity:0;transform:translate(${start[0]}px,${start[1]}px)`]];
  for (let k = 0; k <= samples; k++) {
    const q = pointAt((k / samples) * L);
    spark.push([drawOn + (k / samples) * (drawOff - drawOn), `opacity:1;transform:translate(${n3(q[0])}px,${n3(q[1])}px)`]);
  }
  const end = pointAt(L);
  spark.push([drawOff + 0.5, `opacity:0;transform:translate(${n3(end[0])}px,${n3(end[1])}px)`]);
  spark.push([T, `opacity:0;transform:translate(${n3(end[0])}px,${n3(end[1])}px)`]);

  let css = '';
  css += keyframes('thread', T, [
    [0, `stroke-dashoffset:${n3(L)};opacity:1`],
    [drawOn, `stroke-dashoffset:${n3(L)};opacity:1`],
    [drawOff, 'stroke-dashoffset:0;opacity:1'],
    [fadeOut, 'stroke-dashoffset:0;opacity:1'],
    [fadeOut + 0.8, 'stroke-dashoffset:0;opacity:0'],
    [T, `stroke-dashoffset:0;opacity:0`],
  ]);
  css += `.thread{stroke-dasharray:${n3(L)} ${n3(L + 10)};animation:thread ${T}s linear ${-S}s infinite both}`;
  css += keyframes('spark', T, spark) + `.spark{animation:spark ${T}s linear ${-S}s infinite both}`;
  doors.forEach(([, , len], k) => {
    const t = tAt(len);
    css += keyframes(`door${k}`, T, [
      [0, `fill:${p.wall};r:4px`], [t - 0.05, `fill:${p.wall};r:4px`], [t + 0.15, `fill:${p.goldHi};r:6px`],
      [t + 0.6, `fill:${p.gold};r:5px`], [fadeOut, `fill:${p.gold};r:5px`], [fadeOut + 0.8, `fill:${p.wall};r:4px`], [T, `fill:${p.wall};r:4px`],
    ]);
    css += `.door${k}{animation:door${k} ${T}s linear ${-S}s infinite both}`;
  });
  css += keyframes('core', T, [
    [0, `fill:${p.bg}`], [drawOff - 0.05, `fill:${p.bg}`], [drawOff + 0.2, `fill:${p.goldHi}`],
    [fadeOut, `fill:${p.gold}`], [fadeOut + 0.8, `fill:${p.bg}`], [T, `fill:${p.bg}`],
  ]) + `.core{animation:core ${T}s linear ${-S}s infinite both}`;
  css += keyframes('pulse', T, [
    [0, 'opacity:0;transform:scale(1)'], [drawOff, 'opacity:0;transform:scale(1)'], [drawOff + 0.05, 'opacity:.9;transform:scale(1)'],
    [drawOff + 1.6, 'opacity:0;transform:scale(5)'], [T, 'opacity:0;transform:scale(5)'],
  ]) + `.pulse{animation:pulse ${T}s cubic-bezier(.1,.6,.3,1) ${-S}s infinite both}`;
  css += keyframes('pulse2', T, [
    [0, 'opacity:0;transform:scale(1)'], [drawOff + 0.35, 'opacity:0;transform:scale(1)'], [drawOff + 0.4, 'opacity:.6;transform:scale(1)'],
    [drawOff + 2.2, 'opacity:0;transform:scale(7)'], [T, 'opacity:0;transform:scale(7)'],
  ]) + `.pulse2{animation:pulse2 ${T}s cubic-bezier(.1,.6,.3,1) ${-S}s infinite both}`;
  css += '.spark,.pulse,.pulse2{opacity:0}';

  // Chips under the tagline.
  const chips = [
    [['13 languages', p.muted]],
    [['4 MCP tools', p.muted]],
    [['PASS', p.green], [' · ', p.faint], ['WARN', p.yellow], [' · ', p.faint], ['BLOCK', p.red]],
  ];
  const [chipX, chipY, chipFs, chipCw, chipH, chipGap] = lay.chips;
  let cx0 = chipX;
  const chipSvg = chips.map((parts) => {
    const text = parts.map(([s]) => s).join('');
    const w = text.length * chipCw + chipH - 4;
    const out = `<g><rect x="${n3(cx0)}" y="${chipY}" width="${n3(w)}" height="${chipH}" rx="${chipH / 2}" fill="${p.card}" stroke="${p.border}"/>
<text class="mono" x="${n3(cx0 + (chipH - 4) / 2)}" y="${n3(chipY + chipH / 2 + chipFs * 0.35)}" font-size="${chipFs}" textLength="${n3(text.length * chipCw)}" lengthAdjust="spacingAndGlyphs">${parts.map(([s, c]) => `<tspan fill="${c}">${esc(s)}</tspan>`).join('')}</text></g>`;
    cx0 += w + chipGap;
    return out;
  }).join('\n');

  const body = `<defs>
<pattern id="dots" width="22" height="22" patternUnits="userSpaceOnUse"><circle cx="1.5" cy="1.5" r="1.2" fill="${p.grid}"/></pattern>
<radialGradient id="halo" cx="${cx}" cy="${cy}" r="${260 * lay.s}" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="${p.gold}" stop-opacity="${theme === 'dark' ? 0.16 : 0.12}"/><stop offset="1" stop-color="${p.gold}" stop-opacity="0"/></radialGradient>
<linearGradient id="gold" x1="${lay.grad[0]}" y1="${lay.grad[1]}" x2="${lay.grad[2]}" y2="${lay.grad[3]}" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="${p.gold}" stop-opacity=".55"/><stop offset=".45" stop-color="${p.gold}"/><stop offset="1" stop-color="${p.goldHi}"/></linearGradient>
<filter id="glow" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="${theme === 'dark' ? 3.2 : 2.2}" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>
<clipPath id="card"><rect width="${W}" height="${H}" rx="22"/></clipPath>
</defs>
<g clip-path="url(#card)">
<rect width="${W}" height="${H}" fill="${p.bg}"/>
<rect width="${W}" height="${H}" fill="url(#dots)"/>
<circle cx="${cx}" cy="${cy}" r="${260 * lay.s}" fill="url(#halo)"/>
<g fill="none" stroke="${p.wall}" stroke-width="${lay.wall}" stroke-linecap="round">${walls.join('')}</g>
<circle cx="${cx}" cy="${cy}" r="${n3(204 * lay.s)}" fill="none" stroke="${p.wallSoft}" stroke-width="1.5" stroke-dasharray="2 9"/>
<g fill="none" stroke="url(#gold)" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round" filter="url(#glow)"><path class="thread" d="${d}"/></g>
${doors.map(([x, y], k) => `<circle class="door${k}" cx="${n3(x)}" cy="${n3(y)}" r="5" fill="${p.gold}"/>`).join('')}
<circle class="pulse pivot rm-hide" cx="${cx}" cy="${cy}" r="${lay.core}" fill="none" stroke="${p.gold}" stroke-width="2"/>
<circle class="pulse2 pivot rm-hide" cx="${cx}" cy="${cy}" r="${lay.core}" fill="none" stroke="${p.gold}" stroke-width="1"/>
<circle class="core" cx="${cx}" cy="${cy}" r="${lay.core}" fill="${p.gold}" stroke="${p.gold}" stroke-width="2.5"/>
<circle class="spark rm-hide" r="4.5" fill="${p.goldHi}" filter="url(#glow)"/>
<text class="mono" x="${lay.eyebrow[0]}" y="${lay.eyebrow[1]}" font-size="${lay.eyebrow[2]}" letter-spacing="${lay.eyebrow[3]}" fill="${p.gold}">CODE GRAPH FOR AI CODING AGENTS</text>
<text class="serif" x="${lay.word[0]}" y="${lay.word[1]}" font-size="${lay.word[2]}" fill="${p.text}" letter-spacing="-1">Ariadne</text>
<text class="sans" x="${lay.tag1[0]}" y="${lay.tag1[1]}" font-size="${lay.tag1[2]}" fill="${p.text}" font-weight="500">The thread through the labyrinth.</text>
<text class="sans" x="${lay.tag2[0]}" y="${lay.tag2[1]}" font-size="${lay.tag2[2]}" fill="${p.muted}">Know what a change touches before it lands.</text>
${chipSvg}
</g>
<rect x=".5" y=".5" width="${W - 1}" height="${H - 1}" rx="22" fill="none" stroke="${p.border}"/>`;

  return svg({
    w: W, h: H, css, body,
    title: 'Ariadne — the thread through the labyrinth',
    desc: 'A golden thread runs from the word Ariadne into a circular labyrinth and lights its centre: know what a change touches before it lands.',
  });
}

// ---------------------------------------------------------------------------
// Terminal: `ariadne check` blocks a half-done rename, then passes it
// ---------------------------------------------------------------------------

const BLOCK_RUN = [
  { dim: 'Call resolution: 3/6 call sites linked on evidence (50%); the rest are labelled' },
  '## Ariadne check: BLOCK',
  '',
  '1 file changed against `origin/main`. 1 function touched, 0 tests to run.',
  '',
  '### Findings',
  '',
  '- **BLOCK** `broken-callers`: `tax_for` (billing/tax.py) is removed or renamed by',
  '  this change, but 1 function still calls it. (billing/report.py:4)',
  '  - `tax_line` at billing/report.py:4',
  '',
  '### What the change touches',
  '',
  '| Function | File | Callers | Not in this change | Reached by |',
  '|---|---|---|---|---|',
  '| `compute_tax` | billing/tax.py:4 | 0 | 0 | 0 |',
];

const PASS_RUN = [
  { dim: 'Call resolution: 4/6 call sites linked on evidence (67%); the rest are labelled' },
  '## Ariadne check: PASS',
  '',
  '2 files changed against `origin/main`. 2 functions touched, 1 test to run.',
  '',
  '### What the change touches',
  '',
  '| Function | File | Callers | Not in this change | Reached by |',
  '|---|---|---|---|---|',
  '| `tax_line` | billing/report.py:4 | 1 | 1 | 2 |',
  '| `compute_tax` | billing/tax.py:4 | 1 | 0 | 3 |',
  '',
  '### Tests to run, nearest first',
  '',
  '- `test_summary_includes_tax` in tests/test_report.py (2 calls away)',
];

// The same two reports for a phone: lines re-wrapped at 54 columns, the
// call-resolution note left out, and the table of what the change touches
// marked as elided.
const BLOCK_RUN_NARROW = [
  '## Ariadne check: BLOCK',
  '',
  '1 file changed against `origin/main`.',
  '1 function touched, 0 tests to run.',
  '',
  '### Findings',
  '',
  '- **BLOCK** `broken-callers`: `tax_for`',
  '  (billing/tax.py) is removed or renamed by this',
  '  change, but 1 function still calls it.',
  '  (billing/report.py:4)',
  '  - `tax_line` at billing/report.py:4',
  '',
  { dim: '⋯' },
];

const PASS_RUN_NARROW = [
  '## Ariadne check: PASS',
  '',
  '2 files changed against `origin/main`.',
  '2 functions touched, 1 test to run.',
  '',
  { dim: '⋯' },
  '',
  '### Tests to run, nearest first',
  '',
  '- `test_summary_includes_tax` in',
  '  tests/test_report.py (2 calls away)',
];

/** Colour one line of the report as Markdown would read, keeping every character. */
function mdSpans(line) {
  const c = TERM;
  if (typeof line === 'object') return [[line.dim, c.dim]];
  if (line.startsWith('## ')) {
    const verdict = line.slice('## Ariadne check: '.length);
    const col = verdict === 'BLOCK' ? c.red : verdict === 'WARN' ? c.yellow : c.green;
    return [['## ', c.faint], ['Ariadne check: ', c.text, 700], [verdict, col, 700]];
  }
  if (line.startsWith('### ')) return [['### ', c.faint], [line.slice(4), c.gold, 700]];
  if (/^\|[-|]+\|$/.test(line)) return [[line, c.faint]];
  const out = [];
  for (const tok of line.split(/(`[^`]+`|\*\*[^*]+\*\*|\|)/)) {
    if (!tok) continue;
    if (tok.startsWith('`')) out.push([tok, c.cyan]);
    else if (tok.startsWith('**')) out.push([tok, tok.includes('BLOCK') ? c.red : c.text, 700]);
    else if (tok === '|') out.push([tok, c.faint]);
    else out.push([tok, c.text]);
  }
  return out;
}

function terminal(narrow = false) {
  const c = TERM;
  const W = narrow ? 460 : 940, T = 19, FS = narrow ? 13 : 15, CW = narrow ? 7.8 : 9, LH = narrow ? 20 : 22.5;
  const padX = narrow ? 18 : 26, top = narrow ? 64 : 64;
  const prompt = narrow ? [['$ ', c.gold]] : [['~/shop', c.blue], [' $ ', c.gold]];
  const promptLen = prompt.reduce((n, [t]) => n + t.length, 0);
  const blockRun = narrow ? BLOCK_RUN_NARROW : BLOCK_RUN;
  const passRun = narrow ? PASS_RUN_NARROW : PASS_RUN;
  const lines = Math.max(blockRun.length + 1, passRun.length + 2);
  const H = Math.ceil(top + lines * LH + (narrow ? 22 : 30));
  let css = '';
  const S = 4.2; // the loop starts with the BLOCK verdict on screen
  const parts = [];
  let uid = 0;

  const textLine = (spans, x, y, cls = '') => {
    const len = spans.reduce((s, [t]) => s + [...t].length, 0);
    if (!len) return '';
    return `<text class="mono ${cls}" x="${x}" y="${n3(y)}" font-size="${FS}" textLength="${len * CW}" lengthAdjust="spacingAndGlyphs">${spans
      .map(([t, col, wt]) => `<tspan fill="${col}"${wt ? ` font-weight="${wt}"` : ''}>${esc(t)}</tspan>`)
      .join('')}</text>`;
  };

  // A command typed after the prompt, and shown from `on` until `off`.
  const command = (row, cmd, on, typeFrom, off, sceneCls) => {
    const y = top + row * LH;
    const k = uid++;
    const x0 = padX + promptLen * CW;
    const typeTo = typeFrom + cmd.length * 0.045;
    css += showBetween(`ln${k}`, T, on, off, 0.15) + `.ln${k}{${sceneCls.includes('sceneB') ? 'opacity:0;' : ''}animation:ln${k} ${T}s linear ${-S}s infinite both}`;
    css += keyframes(`cv${k}`, T, [
      [0, 'transform:scaleX(1)'], [typeFrom, `transform:scaleX(1);animation-timing-function:steps(${cmd.length},end)`],
      [typeTo, 'transform:scaleX(0)'], [T, 'transform:scaleX(0)'],
    ]) + `.cv${k}{transform:scaleX(0);transform-box:fill-box;transform-origin:right center;animation:cv${k} ${T}s linear ${-S}s infinite both}`;
    css += keyframes(`cu${k}`, T, [
      [0, 'opacity:0;transform:translateX(0)'], [on, 'opacity:1;transform:translateX(0)'],
      [typeFrom, `opacity:1;transform:translateX(0);animation-timing-function:steps(${cmd.length},end)`],
      [typeTo, `opacity:1;transform:translateX(${cmd.length * CW}px)`],
      [typeTo + 0.25, `opacity:0;transform:translateX(${cmd.length * CW}px)`], [T, `opacity:0;transform:translateX(${cmd.length * CW}px)`],
    ]) + `.cu${k}{opacity:0;animation:cu${k} ${T}s linear ${-S}s infinite both}`;
    parts.push(`<g class="ln${k} ${sceneCls}">
${textLine([...prompt, [cmd, c.text]], padX, y)}
<rect class="cv${k} rm-hide" x="${x0 - 1}" y="${n3(y - FS)}" width="${cmd.length * CW + 2}" height="${LH}" fill="${c.bg}"/>
<rect class="cu${k} rm-hide" x="${x0}" y="${n3(y - FS + 1)}" width="${CW}" height="${FS + 3}" fill="${c.gold}" opacity=".85"/>
</g>`);
    return typeTo;
  };

  const output = (row0, run, from, off, sceneCls) => {
    run.forEach((line, i) => {
      const spans = mdSpans(line);
      const lead = typeof line === 'string' ? line.length - line.trimStart().length : 0;
      if (lead) spans[0][0] = spans[0][0].slice(lead);
      const k = uid++;
      const on = from + (i === 0 ? 0 : 0.35 + i * 0.05);
      css += showBetween(`ln${k}`, T, on, off, 0.12) + `.ln${k}{${sceneCls.includes('sceneB') ? 'opacity:0;' : ''}animation:ln${k} ${T}s linear ${-S}s infinite both}`;
      const s = textLine(spans, padX + lead * CW, top + (row0 + i) * LH, `ln${k} ${sceneCls}`);
      if (s) parts.push(s);
    });
  };

  // Scene A: the rename stops at the definition.
  const aOff = 8.4;
  const aTyped = command(0, 'ariadne check --diff origin/main', 0.2, 0.7, aOff, 'sceneA');
  output(1, blockRun, aTyped + 0.45, aOff, 'sceneA');

  // Scene B: fix the caller, ask again.
  const bOff = 18.2;
  const fix = command(0, "sed -i 's/tax_for/compute_tax/g' billing/report.py", 8.9, 9.3, bOff, 'sceneB rm-hide');
  const bTyped = command(1, 'ariadne check --diff origin/main', fix + 0.35, fix + 0.7, bOff, 'sceneB rm-hide');
  output(2, passRun, bTyped + 0.45, bOff, 'sceneB rm-hide');

  // The verdict and exit code, as a badge in the title bar.
  const badge = (label, col, on, off, cls) => {
    const k = uid++;
    const w = label.length * 8.4 + 34;
    css += keyframes(`bd${k}`, T, [
      [0, 'opacity:0;transform:scale(.6)'], [on, 'opacity:0;transform:scale(.6)'], [on + 0.18, 'opacity:1;transform:scale(1.12)'],
      [on + 0.35, 'opacity:1;transform:scale(1)'], [off, 'opacity:1;transform:scale(1)'], [off + 0.2, 'opacity:0;transform:scale(1)'], [T, 'opacity:0'],
    ]) + `.bd${k}{${cls ? 'opacity:0;' : ''}animation:bd${k} ${T}s ease-out ${-S}s infinite both}`;
    return `<g class="bd${k} pivot ${cls}"><rect x="${W - 20 - w}" y="9" width="${w}" height="24" rx="12" fill="${col}" fill-opacity=".14" stroke="${col}" stroke-opacity=".55"/>
<circle cx="${W - 20 - w + 14}" cy="21" r="4" fill="${col}"/>
<text class="mono" x="${W - 20 - w + 25}" y="25.5" font-size="13" font-weight="700" fill="${col}" textLength="${label.length * 8.4 - 4}" lengthAdjust="spacingAndGlyphs">${label}</text></g>`;
  };
  const verdictA = aTyped + 0.45;
  const verdictB = bTyped + 0.45;


  const body = `<defs><clipPath id="win"><rect width="${W}" height="${H}" rx="14"/></clipPath></defs>
<g clip-path="url(#win)">
<rect width="${W}" height="${H}" fill="${c.bg}"/>
<rect width="${W}" height="42" fill="${c.bar}"/>
<path d="M0 42.5H${W}" stroke="${c.border}"/>
<circle cx="24" cy="21" r="6.5" fill="#FF5F57" fill-opacity=".85"/><circle cx="46" cy="21" r="6.5" fill="#FEBC2E" fill-opacity=".85"/><circle cx="68" cy="21" r="6.5" fill="#28C840" fill-opacity=".85"/>
${narrow ? '' : `<text class="mono" x="${W / 2}" y="26" font-size="13" fill="${c.dim}" text-anchor="middle">ariadne check — ~/shop</text>`}
${badge('BLOCK · exit 1', c.red, verdictA, aOff, '')}
${badge('PASS · exit 0', c.green, verdictB, bOff, 'rm-hide')}
${parts.join('\n')}
</g>
<rect x=".5" y=".5" width="${W - 1}" height="${H - 1}" rx="14" fill="none" stroke="${c.border}"/>`;

  return svg({
    w: W, h: H, css, body,
    title: 'ariadne check: BLOCK, then PASS',
    desc: 'A terminal runs ariadne check --diff origin/main after tax_for was renamed only where it is defined. The verdict is BLOCK, naming tax_line at billing/report.py:4, exit 1. After the caller is fixed, the same command gives PASS, exit 0, and names the test to run.',
  });
}

// ---------------------------------------------------------------------------
// Blast radius: what changing `plural` reaches, from this repository
// ---------------------------------------------------------------------------

function blast(theme) {
  const p = THEMES[theme];
  const W = 1100, H = 460, T = 9;
  const NH = 54;
  // `ariadne blast-radius plural --depth 2` on this repository. Nodes with
  // `left` are placed by their left edge, so a column of names lines up.
  const nodes = {
    plural: { x: 135, y: 300, label: 'plural', sub: 'src/analysis/check.rs:506', kind: 'target' },
    to_markdown: { x: 420, y: 220, label: 'to_markdown', sub: 'analysis/check.rs', kind: 'will' },
    check: { x: 420, y: 380, label: 'check', sub: 'analysis/check.rs', kind: 'will' },
    a_report: { left: 600, y: 160, label: 'a_report_renders_as_json_markdown_and_sarif', sub: 'tests/test_check.rs', kind: 'test' },
    cmd_check: { left: 600, y: 270, label: 'cmd_check', sub: 'commands/check.rs', kind: 'may' },
    check_repository: { left: 600, y: 380, label: 'check_repository', sub: 'analysis/check.rs', kind: 'may' },
  };
  const level = { plural: 0, to_markdown: 1, check: 1, a_report: 2, cmd_check: 2, check_repository: 2 };
  const edges = [
    ['plural', 'to_markdown'], ['plural', 'check'],
    ['to_markdown', 'a_report'], ['to_markdown', 'cmd_check'], ['check', 'check_repository'],
  ];
  const col = { target: p.gold, will: p.red, may: p.orange, test: p.green };
  const soft = { target: p.goldSoft, will: p.redSoft, may: p.orangeSoft, test: p.greenSoft };
  for (const n of Object.values(nodes)) {
    n.w = Math.round(Math.max(n.label.length * 9.4, n.sub.length * 7.2) + 58);
    if (n.left !== undefined) n.x = n.left + n.w / 2;
  }

  const tLevel = (l) => 0.5 + l * 1.05; // when ring l lights
  const off = 7.6;
  const S = 6.0; // the loop starts with every node lit
  let css = '';

  const edgeSvg = edges.map(([a, b], k) => {
    const A = nodes[a], B = nodes[b];
    const x1 = A.x + A.w / 2, y1 = A.y, x2 = B.x - B.w / 2, y2 = B.y;
    const mx = (x1 + x2) / 2;
    const d = `M${x1} ${y1}C${mx} ${y1} ${mx} ${y2} ${x2} ${y2}`;
    const len = Math.hypot(x2 - x1, y2 - y1) * 1.15 + 20;
    const t0 = tLevel(level[a]) + 0.15, t1 = tLevel(level[b]);
    css += keyframes(`ed${k}`, T, [
      [0, `stroke-dashoffset:${n3(len)};opacity:1`], [t0, `stroke-dashoffset:${n3(len)};opacity:1`], [t1, 'stroke-dashoffset:0;opacity:1'],
      [off, 'stroke-dashoffset:0;opacity:1'], [off + 0.6, 'stroke-dashoffset:0;opacity:0'], [T, `stroke-dashoffset:${n3(len)};opacity:0`],
    ]) + `.ed${k}{stroke-dasharray:${n3(len)} ${n3(len)};animation:ed${k} ${T}s cubic-bezier(.4,0,.2,1) ${-S}s infinite both}`;
    const kind = nodes[b].kind;
    return `<path d="M${x1} ${y1}C${mx} ${y1} ${mx} ${y2} ${x2} ${y2}" stroke="${p.wallSoft}" stroke-width="2" fill="none"/>
<path class="ed${k}" d="${d}" stroke="${col[kind]}" stroke-width="2.2" fill="none" stroke-linecap="round"/>`;
  }).join('\n');

  const nodeSvg = Object.entries(nodes).map(([id, n], k) => {
    const t = tLevel(level[id]);
    const c = col[n.kind];
    css += keyframes(`nd${k}`, T, [
      [0, `opacity:.35;transform:scale(.96)`], [t, `opacity:.35;transform:scale(.96)`], [t + 0.15, 'opacity:1;transform:scale(1.06)'],
      [t + 0.4, 'opacity:1;transform:scale(1)'], [off, 'opacity:1;transform:scale(1)'], [off + 0.6, 'opacity:.35;transform:scale(.96)'], [T, 'opacity:.35;transform:scale(.96)'],
    ]) + `.nd${k}{animation:nd${k} ${T}s ease-out ${-S}s infinite both}`;
    const x = n.x - n.w / 2, y = n.y - NH / 2;
    const icon = n.kind === 'test'
      ? `<path d="M${x + 15} ${n.y - 1}l4 4 7-8" stroke="${c}" stroke-width="2.4" fill="none" stroke-linecap="round" stroke-linejoin="round"/>`
      : `<circle cx="${x + 20}" cy="${n.y}" r="5" fill="${c}"/>`;
    return `<g class="nd${k} pivot">
<rect x="${x}" y="${y}" width="${n.w}" height="${NH}" rx="12" fill="${p.card}" stroke="${c}" stroke-opacity="${n.kind === 'target' ? 1 : 0.6}" stroke-width="${n.kind === 'target' ? 2 : 1.4}"/>
<rect x="${x}" y="${y}" width="${n.w}" height="${NH}" rx="12" fill="${soft[n.kind]}"/>
${icon}
<text class="mono" x="${x + 36}" y="${n.y - 3}" font-size="15" font-weight="600" fill="${p.text}">${esc(n.label)}</text>
<text class="mono" x="${x + 36}" y="${n.y + 15}" font-size="11.5" fill="${p.muted}">${esc(n.sub)}</text>
</g>`;
  }).join('\n');

  // A ripple leaves the changed function each cycle.
  const P = nodes.plural;
  css += keyframes('ripple', T, [
    [0, 'opacity:0;transform:scale(.4)'], [0.3, 'opacity:.55;transform:scale(.4)'], [3.6, 'opacity:0;transform:scale(6)'], [T, 'opacity:0;transform:scale(6)'],
  ]) + `.ripple{opacity:0;animation:ripple ${T}s cubic-bezier(.2,.6,.3,1) ${-S}s infinite both}`;

  const tiers = [
    [420, 'WILL BREAK', '2 direct callers', p.red, 1],
    [760, 'MAY BREAK', '3 two calls away, 1 of them a test', p.orange, 2],
  ];
  const tierSvg = tiers.map(([x, h, s, c, l]) => {
    const tw = h.length * 10.3;
    return `<g><circle cx="${n3(x - tw / 2 - 12)}" cy="91.5" r="5" fill="${c}"/><text class="mono" x="${x}" y="96" font-size="13" font-weight="700" letter-spacing="2.5" fill="${p.text}" text-anchor="middle">${h}</text>
<text class="sans" x="${x}" y="114" font-size="13" fill="${p.muted}" text-anchor="middle">${s}</text></g>`;
  }).join('');


  const body = `<defs><clipPath id="card"><rect width="${W}" height="${H}" rx="20"/></clipPath>
<pattern id="dots" width="22" height="22" patternUnits="userSpaceOnUse"><circle cx="1.5" cy="1.5" r="1.1" fill="${p.grid}"/></pattern></defs>
<g clip-path="url(#card)">
<rect width="${W}" height="${H}" fill="${p.bg}"/>
<rect width="${W}" height="${H}" fill="url(#dots)"/>
${[285, 570].map((r) => `<circle cx="${P.x}" cy="${P.y}" r="${r}" fill="none" stroke="${p.wallSoft}" stroke-width="1.5" stroke-dasharray="3 8"/>`).join('')}
<circle class="ripple pivot rm-hide" cx="${P.x}" cy="${P.y}" r="60" fill="none" stroke="${p.gold}" stroke-width="1.5" vector-effect="non-scaling-stroke"/>
<text class="mono" x="32" y="46" font-size="15" fill="${p.muted}"><tspan fill="${p.gold}">$</tspan> ariadne blast-radius plural --depth 2</text>
<text class="mono" x="${W - 32}" y="46" font-size="13" fill="${p.faint}" text-anchor="end">5 symbols · 3 files · run on this repository</text>
${tierSvg}
${edgeSvg}
${nodeSvg}
</g>
<rect x=".5" y=".5" width="${W - 1}" height="${H - 1}" rx="20" fill="none" stroke="${p.border}"/>`;

  return svg({
    w: W, h: H, css, body,
    title: 'Blast radius of plural',
    desc: 'ariadne blast-radius plural --depth 2 on this repository: changing plural will break its 2 direct callers, to_markdown and check, and may break 3 functions two calls away: cmd_check, check_repository, and the test a_report_renders_as_json_markdown_and_sarif.',
  });
}

// ---------------------------------------------------------------------------
// Pipeline: parse → store → resolve → graph → query → serve
// ---------------------------------------------------------------------------

function pipeline(theme) {
  const p = THEMES[theme];
  const W = 1100, H = 200, T = 6.5;
  const stages = [
    ['Parse', 'tree-sitter'],
    ['Store', 'SQLite'],
    ['Resolve', 'imports → calls'],
    ['Graph', 'petgraph'],
    ['Query', 'impact · trace'],
    ['Serve', 'MCP · LSP · CLI'],
  ];
  const cw = 150, gap = (W - 60 - stages.length * cw) / (stages.length - 1);
  const y = 58, ch = 96;
  let css = '';
  const travel = 4.8, t0 = 0.4;
  const xs = stages.map((_, i) => 30 + i * (cw + gap));
  const lineX0 = xs[0] + cw / 2, lineX1 = xs[xs.length - 1] + cw / 2;
  const S = t0 + travel + 0.1; // the loop starts with every stage lit
  const tAtX = (x) => t0 + ((x - lineX0) / (lineX1 - lineX0)) * travel;

  css += keyframes('dot', T, [
    [0, `opacity:0;transform:translateX(0)`], [t0, 'opacity:1;transform:translateX(0)'],
    [t0 + travel, `opacity:1;transform:translateX(${n3(lineX1 - lineX0)}px)`], [t0 + travel + 0.4, `opacity:0;transform:translateX(${n3(lineX1 - lineX0)}px)`],
    [T, `opacity:0;transform:translateX(${n3(lineX1 - lineX0)}px)`],
  ]) + `.dot{opacity:0;animation:dot ${T}s linear ${-S}s infinite both}`;
  css += keyframes('fill', T, [
    [0, 'transform:scaleX(0)'], [t0, 'transform:scaleX(0)'], [t0 + travel, 'transform:scaleX(1)'], [T - 0.4, 'transform:scaleX(1);opacity:1'], [T, 'transform:scaleX(1);opacity:0'],
  ]) + `.fill{transform-box:fill-box;transform-origin:left center;animation:fill ${T}s linear ${-S}s infinite both}`;

  const cards = stages.map(([h, s], i) => {
    const x = xs[i], t = tAtX(x + cw / 2);
    css += keyframes(`st${i}`, T, [
      [0, `stroke:${p.border}`], [t - 0.1, `stroke:${p.border}`], [t + 0.1, `stroke:${p.goldHi}`], [t + 0.8, `stroke:${p.gold}`], [T - 0.4, `stroke:${p.gold}`], [T, `stroke:${p.border}`],
    ]) + `.st${i}{stroke:${p.gold};animation:st${i} ${T}s linear ${-S}s infinite both}`;
    css += keyframes(`gl${i}`, T, [
      [0, 'opacity:0'], [t - 0.1, 'opacity:0'], [t + 0.1, 'opacity:1'], [t + 1.2, 'opacity:.35'], [T - 0.4, 'opacity:.35'], [T, 'opacity:0'],
    ]) + `.gl${i}{opacity:.35;animation:gl${i} ${T}s linear ${-S}s infinite both}`;
    return `<g>
<rect class="gl${i}" x="${x}" y="${y}" width="${cw}" height="${ch}" rx="14" fill="${p.goldSoft}"/>
<rect class="st${i}" x="${x}" y="${y}" width="${cw}" height="${ch}" rx="14" fill="none" stroke="${p.border}" stroke-width="1.5"/>
<text class="mono" x="${x + 18}" y="${y + 28}" font-size="12" fill="${p.gold}" letter-spacing="1.5">0${i + 1}</text>
<text class="sans" x="${x + 18}" y="${y + 58}" font-size="21" font-weight="600" fill="${p.text}">${h}</text>
<text class="mono" x="${x + 18}" y="${y + 80}" font-size="12" fill="${p.muted}">${esc(s)}</text>
</g>`;
  }).join('\n');

  const lineY = y + ch + 22;
  const body = `<defs><filter id="glow" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="3" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs>
<rect width="${W}" height="${H}" rx="20" fill="${p.bg}" stroke="${p.border}"/>
<text class="mono" x="30" y="34" font-size="12.5" letter-spacing="2.5" fill="${p.muted}">HOW AN INDEX IS BUILT AND ANSWERED</text>
${cards}
<path d="M${lineX0} ${lineY}H${lineX1}" stroke="${p.wallSoft}" stroke-width="2"/>
<path class="fill" d="M${lineX0} ${lineY}H${lineX1}" stroke="${p.gold}" stroke-width="2"/>
${xs.map((x) => `<circle cx="${x + cw / 2}" cy="${lineY}" r="4" fill="${p.bg}" stroke="${p.wall}" stroke-width="1.5"/>`).join('')}
<circle class="dot rm-hide" cx="${lineX0}" cy="${lineY}" r="5.5" fill="${p.goldHi}" filter="url(#glow)"/>`;

  return svg({
    w: W, h: H, css, body,
    title: 'How Ariadne works',
    desc: 'Six stages: parse with tree-sitter, store in SQLite, resolve imports and calls, build an in-memory petgraph, answer queries such as impact and trace, and serve them over MCP, LSP, the CLI and a dashboard.',
  });
}

// ---------------------------------------------------------------------------
// Measured: four results, each from a committed script
// ---------------------------------------------------------------------------

function stats(theme) {
  const p = THEMES[theme];
  const W = 1100, H = 214;
  const cards = [
    ['98.6–100%', ["of Ariadne's call edges", 'confirmed by a compiler'], '33 repos · 13 languages', p.gold],
    ['3 vs 9', ['median turns for an agent', 'to answer who calls what'], '44% of tokens · same accuracy', p.blue],
    ['0 of 1,200', ['references missed when', 'an agent renames'], 'with the MCP tools · 64 runs', p.green],
    ['48 of 48', ['callers left behind by a', 'rename, blocked'], 'ariadne check · 8 renames', p.red],
  ];
  const gap = 16, cw = (W - gap * (cards.length - 1)) / cards.length;
  let css = '';
  const defs = `<defs><linearGradient id="shine" x1="0" x2="1"><stop offset="0" stop-color="#fff" stop-opacity="0"/><stop offset=".5" stop-color="#fff" stop-opacity="${theme === 'dark' ? 0.9 : 0.75}"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient></defs>`;
  const body = defs + cards.map(([big, cap, sub, c], i) => {
    const x = i * (cw + gap);
    const run = cw - 48 - 70;
    css += keyframes(`sh${i}`, 5, [[0, 'opacity:0;transform:translateX(0)'], [0.2, 'opacity:1;transform:translateX(0)'], [1.6, `opacity:1;transform:translateX(${n3(run)}px)`], [1.8, `opacity:0;transform:translateX(${n3(run)}px)`], [5, `opacity:0;transform:translateX(${n3(run)}px)`]]);
    css += `.sh${i}{opacity:0;animation:sh${i} 5s cubic-bezier(.4,0,.2,1) ${n3(-5 + i * 0.45)}s infinite both}`;
    return `<g>
<rect x="${x + 0.5}" y=".5" width="${cw - 1}" height="${H - 1}" rx="18" fill="${p.bg}" stroke="${p.border}"/>
<rect x="${x + 24}" y="26" width="${cw - 48}" height="3" rx="1.5" fill="${c}"/>
<rect class="sh${i} rm-hide" x="${x + 24}" y="25" width="70" height="5" rx="2.5" fill="url(#shine)"/>
<text class="sans" x="${x + 24}" y="90" font-size="40" font-weight="700" fill="${p.text}" letter-spacing="-0.5">${esc(big)}</text>
<text class="sans" x="${x + 24}" y="125" font-size="15.5" fill="${p.text}">${esc(cap[0])}</text>
<text class="sans" x="${x + 24}" y="146" font-size="15.5" fill="${p.text}">${esc(cap[1])}</text>
<text class="mono" x="${x + 24}" y="184" font-size="12" fill="${p.muted}">${esc(sub)}</text>
</g>`;
  }).join('\n');
  return svg({
    w: W, h: H, css, body,
    title: 'What has been measured',
    desc: 'Call edges: 98.6% to 100% precision against compilers over 33 repositories in all 13 languages. An agent answers in 3 turns instead of 9 with 44% of the tokens and the same accuracy. 0 of 1,200 references missed in renames with the MCP tools over 64 runs. ariadne check blocked 48 of 48 callers left behind.',
  });
}

// ---------------------------------------------------------------------------
// Languages
// ---------------------------------------------------------------------------

function languages(theme) {
  const p = THEMES[theme];
  const W = 1100, H = 124, LT = 7;
  const langs = [
    ['Rust', '#DEA584'], ['TypeScript', '#3178C6'], ['JavaScript', '#F1E05A'], ['Python', '#3572A5'], ['Go', '#00ADD8'],
    ['Java', '#B07219'], ['C#', '#178600'], ['Ruby', '#CC342D'], ['PHP', '#4F5D95'], ['C', '#A8B9CC'],
    ['C++', '#F34B7D'], ['Kotlin', '#A97BFF'], ['Swift', '#F05138'],
  ];
  const rows = [langs.slice(0, 7), langs.slice(7)];
  rows[1].push(['+ your own, as WASM', null]);
  let css = '';
  let k = 0;
  const body = rows.map((row, r) => {
    const widths = row.map(([n, c]) => n.length * 9.2 + (c ? 46 : 30));
    const total = widths.reduce((a, b) => a + b, 0) + (row.length - 1) * 10;
    let x = (W - total) / 2;
    return row.map(([name, c], i) => {
      const w = widths[i], y = 10 + r * 56;
      if (c) {
        const t = 0.3 + k * 0.3;
        css += keyframes(`hl${k}`, LT, [[0, 'opacity:0;transform:scale(1)'], [t, 'opacity:0;transform:scale(1)'], [t + 0.05, 'opacity:.7;transform:scale(1)'], [t + 1.1, 'opacity:0;transform:scale(2.8)'], [LT, 'opacity:0;transform:scale(2.8)']]);
        css += `.hl${k}{opacity:0;animation:hl${k} ${LT}s ease-out infinite both}`;
      }
      const out = `<g><rect x="${n3(x)}" y="${y}" width="${n3(w)}" height="44" rx="22" fill="${c ? p.card : 'none'}" stroke="${c ? p.border : p.wall}" ${c ? '' : 'stroke-dasharray="4 4"'}/>
${c ? `<circle class="hl${k} pivot rm-hide" cx="${n3(x + 22)}" cy="${y + 22}" r="6" fill="none" stroke="${c}" stroke-width="1.5"/><circle cx="${n3(x + 22)}" cy="${y + 22}" r="6" fill="${c}"/>` : ''}
<text class="sans" x="${n3(x + (c ? 36 : 15))}" y="${y + 28}" font-size="16" font-weight="${c ? 600 : 400}" fill="${c ? p.text : p.muted}">${esc(name)}</text></g>`;
      x += w + 10;
      k++;
      return out;
    }).join('\n');
  }).join('\n');
  return svg({
    w: W, h: H, css, body,
    title: 'Thirteen languages',
    desc: 'Rust, TypeScript, JavaScript, Python, Go, Java, C#, Ruby, PHP, C, C++, Kotlin and Swift, each checked against a compiler, plus parser plugins compiled to WebAssembly.',
  });
}

// ---------------------------------------------------------------------------
// Divider: a thread between sections
// ---------------------------------------------------------------------------

function divider(theme) {
  const p = THEMES[theme];
  const W = 1100, H = 30, T = 6;
  // A slow wave, flat at the ends, with a knot at the middle.
  let d = 'M0 15';
  for (let x = 10; x <= W; x += 10) {
    const fade = Math.sin((Math.PI * x) / W);
    d += `L${x} ${n3(15 + Math.sin(x / 38) * 3.2 * fade)}`;
  }
  const css = keyframes('flow', T, [[0, 'stroke-dashoffset:0'], [T, `stroke-dashoffset:-${W + 160}`]]) +
    `.flow{stroke-dasharray:160 ${W};animation:flow ${T}s cubic-bezier(.45,0,.55,1) infinite}`;
  const body = `<defs>
<linearGradient id="base" x1="0" x2="${W}" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="${p.gold}" stop-opacity="0"/><stop offset=".25" stop-color="${p.gold}" stop-opacity=".75"/><stop offset=".75" stop-color="${p.gold}" stop-opacity=".75"/><stop offset="1" stop-color="${p.gold}" stop-opacity="0"/></linearGradient>
<filter id="glow" x="-10%" y="-200%" width="120%" height="500%"><feGaussianBlur stdDeviation="2"/></filter></defs>
<path d="${d}" fill="none" stroke="url(#base)" stroke-width="1.6" stroke-linecap="round"/>
<g class="rm-hide"><path class="flow" d="${d}" fill="none" stroke="${p.goldHi}" stroke-width="3" stroke-linecap="round" filter="url(#glow)"/>
<path class="flow" d="${d}" fill="none" stroke="${p.goldHi}" stroke-width="1.8" stroke-linecap="round"/></g>
<path d="M${W / 2 - 7} 15l7-7 7 7-7 7z" fill="${p.gold}"/>`;
  return svg({ w: W, h: H, css, body, title: 'Section divider', desc: 'A golden thread.' });
}

// ---------------------------------------------------------------------------
// Agent session: impact before the edit, check and a test after it
// ---------------------------------------------------------------------------

// What each tool answered on the three-file repository, condensed to its
// fields; the agent's own sentences are illustrative.
const IMPACT_ANSWER = [
  ['callers', 'tax_line', 'billing/report.py:4', 'distance 1 · import_guided'],
  ['', 'summary', 'billing/report.py:8', 'distance 2 · via tax_line'],
  ['tests', 'test_summary_includes_tax', 'tests/test_report.py:8', 'distance 3'],
];

function agentDemo(narrow = false) {
  const c = TERM;
  // On a phone the window is half as wide: each caller takes two lines, the
  // sentences wrap sooner, and the type is a little smaller.
  const W = narrow ? 460 : 940, T = 13, padX = narrow ? 18 : 28, FS = narrow ? 12.5 : 14, CW = narrow ? 7.5 : 8.4;
  const SAY = narrow ? 14 : 15, SAY_LH = narrow ? 19 : 21;
  const DIFF_FS = narrow ? 12 : 13.5, DIFF_CW = narrow ? 7.2 : 8.1;
  // Times below are written at a relaxed pace and played at K of it, so the
  // session builds quickly and stays finished for most of the loop.
  const K = 0.6;
  const S = 7; // the loop starts with the session finished
  let css = '';
  const parts = [];
  let y = 70;
  let uid = 0;
  const show = (on, off = T - 0.6) => {
    const k = uid++;
    css += showBetween(`a${k}`, T, on * K, off, 0.2) + `.a${k}{animation:a${k} ${T}s linear ${-S}s infinite both}`;
    return `a${k}`;
  };
  const mono = (spans, x, yy, cls = '', size = FS, cw = CW) => {
    const len = spans.reduce((s, [t]) => s + [...t].length, 0);
    return `<text class="mono ${cls}" x="${x}" y="${n3(yy)}" font-size="${size}" textLength="${n3(len * cw)}" lengthAdjust="spacingAndGlyphs">${spans
      .map(([t, col, wt]) => `<tspan fill="${col}"${wt ? ` font-weight="${wt}"` : ''}>${esc(t)}</tspan>`).join('')}</text>`;
  };
  const sans = (text, x, yy, col, cls = '') =>
    `<text class="sans ${cls}" x="${x}" y="${n3(yy)}" font-size="${SAY}" fill="${col}">${esc(text)}</text>`;
  // The elbow that ties a tool's answer to its call, drawn so no font decides its width.
  const elbow = (x, yy) => `<path d="M${x} ${n3(yy - 15)}V${n3(yy - 5)}H${x + 8}" fill="none" stroke="${c.faint}" stroke-width="1.5"/>`;
  const toolHead = (name, args, yy, cls) => `<g class="${cls}"><circle cx="${padX + 5}" cy="${n3(yy - 5)}" r="4.5" fill="${c.gold}"/>
${mono([[name, c.text, 700], ['  ', c.dim], [args, c.dim]], padX + 18, yy)}</g>`;
  const say = (lines, at) => {
    const cls = show(at);
    for (const line of lines) {
      parts.push(sans(line, padX, y, c.text, cls));
      y += SAY_LH;
    }
  };

  // 1. The request, typed.
  const prompt = 'Rename tax_for to compute_tax.';
  const PFS = narrow ? 14 : 15, PCW = narrow ? 8.4 : 9;
  const typeFrom = 0.5, typeTo = typeFrom + prompt.length * 0.045;
  const kp = uid++;
  css += keyframes(`cv${kp}`, T, [
    [0, 'transform:scaleX(1)'], [typeFrom * K, `transform:scaleX(1);animation-timing-function:steps(${prompt.length},end)`],
    [typeTo * K, 'transform:scaleX(0)'], [T, 'transform:scaleX(0)'],
  ]) + `.cv${kp}{transform:scaleX(0);transform-box:fill-box;transform-origin:right center;animation:cv${kp} ${T}s linear ${-S}s infinite both}`;
  const pc = show(0.1);
  parts.push(`<g class="${pc}"><rect x="${padX - 8}" y="${y - 22}" width="${W - 2 * padX + 16}" height="36" rx="9" fill="#151C26" stroke="${c.border}"/>
${mono([['›', c.gold, 700], [' ', c.text], [prompt, c.text]], padX + 6, y, '', PFS, PCW)}
<rect class="cv${kp} rm-hide" x="${padX + 6 + 2 * PCW - 1}" y="${y - 16}" width="${prompt.length * PCW + 2}" height="22" fill="#151C26"/></g>`);
  y += 46;

  // 2. impact, and what it answered.
  let t = typeTo + 0.5;
  parts.push(toolHead('impact', '{"symbol": "tax_for", "depth": 0}', y, show(t)));
  y += 24;
  IMPACT_ANSWER.forEach(([group, name, where, why], i) => {
    const cls = show(t + 0.45 + i * 0.12);
    const nameCol = group === 'tests' ? c.green : c.cyan;
    if (narrow) {
      parts.push(`<g class="${cls}">${i === 0 ? elbow(padX + 21, y) : ''}${mono([['  ', c.faint], [name.padEnd(26), nameCol], [where, c.text]], padX + 18, y)}
${mono([['    ', c.faint], [why, c.dim]], padX + 18, y + 17)}</g>`);
      y += 38;
    } else {
      parts.push(`<g class="${cls}">${i === 0 ? elbow(padX + 21, y) : ''}${mono([['  ', c.faint], [group.padEnd(9), c.dim], [name.padEnd(27), nameCol], [where.padEnd(24), c.text], [why, c.dim]], padX + 18, y)}</g>`);
      y += 21;
    }
  });
  y += narrow ? 6 : 12;
  t += 1.3;
  say(narrow
    ? ['One function calls tax_for, and one test reaches', 'it three calls back. I will rename the definition', 'and both references in report.py.']
    : ['One function calls tax_for, and one test reaches it three calls back.', 'I will rename the definition and both references in report.py.'], t);
  y += 13;

  // 3. The edits, as diffs.
  const diff = (file, lines, at) => {
    const head = show(at);
    parts.push(toolHead('edit', file, y, head));
    y += 10;
    lines.forEach(([sign, text], i) => {
      const cls = show(at + 0.25 + i * 0.1);
      const col = sign === '-' ? c.red : c.green;
      parts.push(`<g class="${cls}"><rect x="${padX + 16}" y="${y + 1}" width="${W - 2 * padX - 16}" height="20" rx="4" fill="${col}" fill-opacity=".09"/>
${mono([[sign + ' ', col, 700], [text, sign === '-' ? '#E8B4B4' : '#B8E8C8']], padX + 26, y + 15.5, '', DIFF_FS, DIFF_CW)}</g>`);
      y += 21;
    });
    y += 18;
  };
  t += 1.4;
  diff('billing/tax.py', [['-', 'def tax_for(amount):'], ['+', 'def compute_tax(amount):']], t);
  t += 0.9;
  diff('billing/report.py', [
    ['-', 'from billing.tax import tax_for'], ['+', 'from billing.tax import compute_tax'],
    ['-', '    return f"Tax: {tax_for(order.total)}"'], ['+', '    return f"Tax: {compute_tax(order.total)}"'],
  ], t);

  // 4. The check and the test.
  t += 1.2;
  const run = (cmd, answer, at) => {
    parts.push(toolHead('run', cmd, y, show(at)));
    y += 22;
    const cls = show(at + 0.5);
    answer.forEach((spans, i) => {
      parts.push(`<g class="${cls}">${i === 0 ? elbow(padX + 21, y) : ''}${mono([['  ', c.faint], ...spans], padX + 18, y)}</g>`);
      y += 18;
    });
    y += 12;
  };
  run('ariadne check --diff origin/main', narrow
    ? [[['Ariadne check: ', c.text, 700], ['PASS', c.green, 700]], [['2 files changed, 2 functions touched,', c.dim]], [['1 test to run.', c.dim]]]
    : [[['Ariadne check: ', c.text, 700], ['PASS', c.green, 700], ['  2 files changed, 2 functions touched, 1 test to run.', c.dim]]], t);
  t += 1.0;
  run('python -m pytest -q tests/test_report.py', [[['1 passed', c.green, 700], [' in 0.01s', c.dim]]], t);
  t += 0.9;
  say(['Renamed in two files. Nothing calls tax_for any more.'], t);
  const H = Math.ceil(y + 10);

  const body = `<defs><clipPath id="win"><rect width="${W}" height="${H}" rx="14"/></clipPath></defs>
<g clip-path="url(#win)">
<rect width="${W}" height="${H}" fill="${c.bg}"/>
<rect width="${W}" height="42" fill="${c.bar}"/>
<path d="M0 42.5H${W}" stroke="${c.border}"/>
<circle cx="24" cy="21" r="6.5" fill="#FF5F57" fill-opacity=".85"/><circle cx="46" cy="21" r="6.5" fill="#FEBC2E" fill-opacity=".85"/><circle cx="68" cy="21" r="6.5" fill="#28C840" fill-opacity=".85"/>
<text class="mono" x="${narrow ? W - 18 : W / 2}" y="26" font-size="${narrow ? 11.5 : 13}" fill="${c.dim}" text-anchor="${narrow ? 'end' : 'middle'}">${narrow ? 'agent with Ariadne — ~/shop' : "coding agent, with Ariadne's MCP tools — ~/shop"}</text>
${parts.join('\n')}
</g>
<rect x=".5" y=".5" width="${W - 1}" height="${H - 1}" rx="14" fill="none" stroke="${c.border}"/>`;
  return svg({
    w: W, h: H, css, body,
    title: 'An agent renames a function with Ariadne',
    desc: 'Asked to rename tax_for, an agent calls impact, which names tax_line at billing/report.py:4 as the one direct caller and test_summary_includes_tax as the test three calls back. The agent edits billing/tax.py and both references in billing/report.py; ariadne check says PASS and the test passes.',
  });
}

// ---------------------------------------------------------------------------
// Charts for the benchmarks. Palettes are checked with the dataviz skill's
// validate_palette.js against each theme's surface: series 1 and 2 pass every
// check in both themes. Text is never drawn in a series colour.
// ---------------------------------------------------------------------------

const CHART = {
  dark: { s1: '#BF9238', s2: '#4B91E6', quiet: '#4A5260', grid: '#1C232D', axis: '#2A323E', ring: '#0A0D12' },
  light: { s1: '#A87527', s2: '#2563EB', quiet: '#BCC2CA', grid: '#ECE7DC', axis: '#D9D2C4', ring: '#FBFAF6' },
};

function chartFrame(p, W, H, title, subtitle, legend, inner) {
  const legendSvg = legend.map(([label, col], i, all) => {
    const x = W - 28 - all.slice(i).reduce((s, [l]) => s + l.length * 7.6 + 40, 0);
    return `<circle cx="${n3(x + 6)}" cy="38" r="5" fill="${col}"/><text class="sans" x="${n3(x + 17)}" y="43" font-size="13.5" fill="${p.muted}">${esc(label)}</text>`;
  }).join('');
  return `<rect x=".5" y=".5" width="${W - 1}" height="${H - 1}" rx="18" fill="${p.bg}" stroke="${p.border}"/>
<text class="sans" x="28" y="43" font-size="17" font-weight="600" fill="${p.text}">${esc(title)}</text>
<text class="sans" x="28" y="66" font-size="13.5" fill="${p.muted}">${esc(subtitle)}</text>
${legendSvg}
${inner}`;
}

/** Bars that grow from their baseline each cycle, complete in the still frame. */
function growBar(name, T, S, on, css) {
  return css + keyframes(name, T, [
    [0, 'transform:scaleX(0)'], [on, 'transform:scaleX(0)'], [on + 1.1, 'transform:scaleX(1)'], [T, 'transform:scaleX(1)'],
  ]) + `.${name}{transform-box:fill-box;transform-origin:left center;animation:${name} ${T}s cubic-bezier(.2,.7,.2,1) ${-S}s infinite both}`;
}

/** A horizontal bar: square at the baseline, 4px round at its end. */
function hbar(x, y, w, h, fill, cls) {
  const r = Math.min(4, w / 2);
  return `<path class="${cls}" d="M${n3(x)} ${n3(y)}H${n3(x + w - r)}Q${n3(x + w)} ${n3(y)} ${n3(x + w)} ${n3(y + r)}V${n3(y + h - r)}Q${n3(x + w)} ${n3(y + h)} ${n3(x + w - r)} ${n3(y + h)}H${n3(x)}Z" fill="${fill}"/>`;
}

function accuracy(theme) {
  const p = THEMES[theme], k = CHART[theme];
  const rows = [
    ['Go', 'cobra', 100.0, 100.0], ['PHP', 'monolog', 100.0, 100.0], ['C++', 'leveldb', 100.0, 99.8],
    ['C', 'lua', 100.0, 99.7], ['Python', 'flask', 99.7, 98.1], ['Rust', 'ripgrep', 99.9, 97.9],
    ['Java', 'jsoup', 100.0, 97.9], ['Ruby', 'rack', 100.0, 97.1], ['Kotlin', 'moshi', 99.9, 96.1],
    ['Swift', 'swift-argument-parser', 100.0, 95.7], ['C#', 'YamlDotNet', 100.0, 94.3],
    ['JavaScript', 'ws', 100.0, 92.8], ['TypeScript', 'hono', 99.7, 85.4],
  ];
  const W = 1100, x0 = 330, x1 = 1060, lo = 75, hi = 100, top = 124, RH = 27, T = 10, S = 4;
  const X = (v) => x0 + ((v - lo) / (hi - lo)) * (x1 - x0);
  const H = top + rows.length * RH + 48;
  let css = '';
  const grid = [75, 80, 85, 90, 95, 100].map((v) => `<path d="M${n3(X(v))} ${top - 14}V${top + rows.length * RH - 8}" stroke="${k.grid}"/>
<text class="mono" x="${n3(X(v))}" y="${top + rows.length * RH + 14}" font-size="12" fill="${p.muted}" text-anchor="middle">${v}%</text>`).join('');
  const target = (v, label, anchor) => `<path d="M${n3(X(v))} ${top - 22}V${top + rows.length * RH - 8}" stroke="${p.muted}" stroke-opacity=".7" stroke-dasharray="3 4"/>
<text class="mono" x="${n3(X(v) + (anchor === 'end' ? -6 : 6))}" y="${top - 26}" font-size="11.5" fill="${p.muted}" text-anchor="${anchor}">${label}</text>`;
  const body = rows.map(([lang, repo, prec, rec], i) => {
    const y = top + i * RH;
    const on = 0.3 + i * 0.07;
    css += keyframes(`r${i}`, T, [
      [0, `opacity:0;transform:translateX(${n3(X(lo) - X(rec))}px)`], [on, `opacity:0;transform:translateX(${n3(X(lo) - X(rec))}px)`],
      [on + 0.2, `opacity:1;transform:translateX(${n3((X(lo) - X(rec)) * 0.7)}px)`], [on + 1.2, 'opacity:1;transform:translateX(0)'],
      [T - 0.6, 'opacity:1;transform:translateX(0)'], [T - 0.2, 'opacity:0;transform:translateX(0)'], [T, `opacity:0;transform:translateX(0)`],
    ]) + `.r${i}{animation:r${i} ${T}s cubic-bezier(.2,.7,.2,1) ${-S}s infinite both}`;
    css += keyframes(`q${i}`, T, [
      [0, `opacity:0;transform:translateX(${n3(X(lo) - X(prec))}px)`], [on + 0.15, `opacity:0;transform:translateX(${n3(X(lo) - X(prec))}px)`],
      [on + 0.35, `opacity:1;transform:translateX(${n3((X(lo) - X(prec)) * 0.7)}px)`], [on + 1.35, 'opacity:1;transform:translateX(0)'],
      [T - 0.6, 'opacity:1;transform:translateX(0)'], [T - 0.2, 'opacity:0;transform:translateX(0)'], [T, `opacity:0;transform:translateX(0)`],
    ]) + `.q${i}{animation:q${i} ${T}s cubic-bezier(.2,.7,.2,1) ${-S}s infinite both}`;
    css += keyframes(`l${i}`, T, [
      [0, 'opacity:0'], [on + 1.2, 'opacity:0'], [on + 1.5, 'opacity:1'], [T - 0.6, 'opacity:1'], [T - 0.2, 'opacity:0'], [T, 'opacity:0'],
    ]) + `.l${i}{animation:l${i} ${T}s linear ${-S}s infinite both}`;
    const note = rec < 90 ? `<text class="sans" x="${n3(X(rec) - 12)}" y="${y + 5}" font-size="12.5" fill="${p.text}" text-anchor="end">recall ${rec}%</text>` : '';
    return `<text class="sans" x="28" y="${y + 5}" font-size="14.5" font-weight="600" fill="${p.text}">${esc(lang)}</text>
<text class="mono" x="128" y="${y + 5}" font-size="12" fill="${p.muted}">${esc(repo)}</text>
<path class="l${i}" d="M${n3(X(rec))} ${y}H${n3(X(prec))}" stroke="${k.quiet}" stroke-width="2"/>
<circle class="r${i}" cx="${n3(X(rec))}" cy="${y}" r="5.5" fill="${k.s2}" stroke="${k.ring}" stroke-width="2"/>
<circle class="q${i}" cx="${n3(X(prec))}" cy="${y}" r="5.5" fill="${k.s1}" stroke="${k.ring}" stroke-width="2"/>
${note ? `<g class="l${i}">${note}</g>` : ''}`;
  }).join('\n');
  const inner = `${grid}${target(98, 'precision target 98%', 'end')}${target(80, 'recall target 80%', 'start')}${body}`;
  return svg({
    w: W, h: H, css,
    body: chartFrame(p, W, H, 'Call edges, checked against each language’s compiler', 'Precision and recall on 13 pinned repositories, one per language', [['Precision', k.s1], ['Recall', k.s2]], inner),
    title: 'Accuracy by language',
    desc: `Precision and recall of Ariadne's call edges against each language's compiler. ${rows.map(([l, r, pr, rc]) => `${l} (${r}): precision ${pr}%, recall ${rc}%`).join('; ')}.`,
  });
}

function scale(theme) {
  const p = THEMES[theme], k = CHART[theme];
  const rows = [['axum', '490 files', 0.7, 0.7], ['django', '7,085 files', 11.2, 0.8], ['rust-lang/rust', '63,255 files', 65.4, 1.1]];
  const W = 1100, top = 128, RH = 46, BH = 22, T = 9, S = 3;
  const H = top + rows.length * RH + 40;
  const panels = [
    { x0: 290, x1: 640, max: 70, ticks: [0, 20, 40, 60], unit: (v) => `${v} s`, tick: (v) => `${v} s`, title: 'Cold index', col: 2 },
    { x0: 730, x1: 1040, max: 1.2, ticks: [0, 0.5, 1], unit: (v) => `${v} ms`, tick: (v) => `${v} ms`, title: 'MCP query, median', col: 3 },
  ];
  let css = '';
  const inner = panels.map((pn, pi) => {
    const X = (v) => pn.x0 + (v / pn.max) * (pn.x1 - pn.x0);
    const grid = pn.ticks.map((v) => `<path d="M${n3(X(v))} ${top - 8}V${top + rows.length * RH - 14}" stroke="${v === 0 ? k.axis : k.grid}"/>
<text class="mono" x="${n3(X(v))}" y="${top + rows.length * RH + 6}" font-size="12" fill="${p.muted}" text-anchor="middle">${pn.tick(v)}</text>`).join('');
    const bars = rows.map((r, i) => {
      const v = r[pn.col], y = top + i * RH;
      const name = `b${pi}${i}`;
      css = growBar(name, T, S, 0.3 + i * 0.15 + pi * 0.2, css);
      const w = Math.max(2, X(v) - X(0));
      return `${hbar(X(0), y - BH / 2 + 4, w, BH, k.s1, name)}
<text class="mono" x="${n3(X(0) + w + 8)}" y="${y + 9}" font-size="13" fill="${p.text}">${pn.unit(v)}</text>`;
    }).join('\n');
    return `<text class="sans" x="${pn.x0}" y="${top - 22}" font-size="14" font-weight="600" fill="${p.text}">${pn.title}</text>${grid}${bars}`;
  }).join('\n') + rows.map(([name, files], i) => {
    const y = top + i * RH;
    return `<text class="sans" x="28" y="${y + 5}" font-size="15" font-weight="600" fill="${p.text}">${esc(name)}</text>
<text class="mono" x="28" y="${y + 23}" font-size="12" fill="${p.muted}">${esc(files)}</text>`;
  }).join('\n');
  return svg({
    w: W, h: H, css,
    body: chartFrame(p, W, H, 'Indexing grows with the repository. Answers stay near a millisecond.', 'Three pinned repositories, release build, 4-core Linux VM', [], inner),
    title: 'Index and query time at three repository sizes',
    desc: `Cold index time and median MCP query time. ${rows.map(([n, f, c, q]) => `${n} (${f}): cold index ${c} s, query ${q} ms`).join('; ')}.`,
  });
}

function agentBench(theme) {
  const p = THEMES[theme], k = CHART[theme];
  const panels = [
    { title: 'Turns, median', max: 10, ticks: [0, 5, 10], fmt: (v) => String(v), a: 3, b: 9 },
    { title: 'Billed tokens, 14 hardest tasks', max: 120000, ticks: [0, 50000, 100000], fmt: (v) => v.toLocaleString('en-US'), tick: (v) => (v ? `${v / 1000}K` : '0'), a: 31009, b: 116112 },
    { title: 'Accuracy of the answers', max: 1, ticks: [0, 0.5, 1], fmt: (v) => v.toFixed(3), tick: (v) => String(v), a: 0.924, b: 0.918 },
  ];
  const W = 1100, top = 140, BH = 22, T = 9, S = 3;
  const H = top + 2 * 34 + 58;
  const pw = (W - 56 - 2 * 36) / 3;
  let css = '';
  const inner = panels.map((pn, pi) => {
    const x0 = 28 + pi * (pw + 36), x1 = x0 + pw - 70;
    const X = (v) => x0 + (v / pn.max) * (x1 - x0);
    const grid = pn.ticks.map((v) => `<path d="M${n3(X(v))} ${top - 14}V${top + 2 * 34 - 6}" stroke="${v === 0 ? k.axis : k.grid}"/>
<text class="mono" x="${n3(X(v))}" y="${top + 2 * 34 + 12}" font-size="12" fill="${p.muted}" text-anchor="middle">${(pn.tick || String)(v)}</text>`).join('');
    const bars = [[pn.a, k.s1], [pn.b, k.quiet]].map(([v, col], i) => {
      const y = top + i * 34;
      const name = `g${pi}${i}`;
      css = growBar(name, T, S, 0.3 + pi * 0.2 + i * 0.12, css);
      const w = Math.max(2, X(v) - X(0));
      return `${hbar(X(0), y - 4, w, BH, col, name)}
<text class="mono" x="${n3(X(0) + w + 8)}" y="${y + 12}" font-size="13" fill="${p.text}">${pn.fmt(v)}</text>`;
    }).join('\n');
    return `<text class="sans" x="${x0}" y="${top - 26}" font-size="14" font-weight="600" fill="${p.text}">${esc(pn.title)}</text>${grid}${bars}`;
  }).join('\n');
  return svg({
    w: W, h: H, css,
    body: chartFrame(p, W, H, 'Fewer turns, fewer tokens, the same accuracy', 'One coding agent, 30 structural questions over six repositories, two model tiers', [['With Ariadne', k.s1], ['Text search only', k.quiet]], inner),
    title: 'An agent with and without Ariadne',
    desc: 'Median turns: 3 with Ariadne, 9 with text search only. Median billed tokens on the 14 hardest tasks: 31,009 against 116,112. Accuracy of the answers: 0.924 against 0.918.',
  });
}

// ---------------------------------------------------------------------------
// Narrow layouts, for phones. The README serves them below 600px of width,
// where a 1100px picture would shrink its type to a few pixels. Each tells
// the same story as its wide twin, rearranged into one column.
// ---------------------------------------------------------------------------

const NW = 460;

/** The card every narrow picture sits on. */
function narrowCard(p, H, inner) {
  return `<rect x=".5" y=".5" width="${NW - 1}" height="${H - 1}" rx="16" fill="${p.bg}" stroke="${p.border}"/>\n${inner}`;
}

function blastNarrow(theme) {
  const p = THEMES[theme];
  const T = 9, S = 6, off = 7.6;
  // The same five dependents as the wide graph, as a tree: each level one
  // indent further in, the tier shown by the colour of each node's dot.
  const rows = [
    { label: 'plural', sub: 'src/analysis/check.rs:506', kind: 'target', depth: 0 },
    { label: 'to_markdown', sub: 'analysis/check.rs', kind: 'will', depth: 1, parent: 0 },
    { label: 'a_report_renders_as_json_…', sub: 'tests/test_check.rs', kind: 'test', depth: 2, parent: 1 },
    { label: 'cmd_check', sub: 'commands/check.rs', kind: 'may', depth: 2, parent: 1 },
    { label: 'check', sub: 'analysis/check.rs', kind: 'will', depth: 1, parent: 0 },
    { label: 'check_repository', sub: 'analysis/check.rs', kind: 'may', depth: 2, parent: 4 },
  ];
  const col = { target: p.gold, will: p.red, may: p.orange, test: p.green };
  const soft = { target: p.goldSoft, will: p.redSoft, may: p.orangeSoft, test: p.greenSoft };
  const top = 118, step = 60, NH = 44, indent = 34, x0 = 20;
  rows.forEach((r, i) => {
    r.x = x0 + r.depth * indent;
    r.y = top + i * step;
    r.w = Math.round(Math.max(r.label.length * 8.2, r.sub.length * 6.4) + 46);
  });
  const H = top + (rows.length - 1) * step + NH / 2 + 22;
  const tLevel = (l) => 0.5 + l * 1.05;
  let css = '';
  const edges = rows.filter((r) => r.parent !== undefined).map((r, k) => {
    const P = rows[r.parent];
    const ax = P.x + 16, ay = P.y + NH / 2, bx = r.x, by = r.y;
    const d = `M${ax} ${ay}V${by - 8}Q${ax} ${by} ${ax + 8} ${by}H${bx}`;
    const len = by - ay + (bx - ax) + 4;
    const t0 = tLevel(P.depth) + 0.15, t1 = tLevel(r.depth);
    css += keyframes(`ne${k}`, T, [
      [0, `stroke-dashoffset:${n3(len)};opacity:1`], [t0, `stroke-dashoffset:${n3(len)};opacity:1`], [t1, 'stroke-dashoffset:0;opacity:1'],
      [off, 'stroke-dashoffset:0;opacity:1'], [off + 0.6, 'stroke-dashoffset:0;opacity:0'], [T, `stroke-dashoffset:${n3(len)};opacity:0`],
    ]) + `.ne${k}{stroke-dasharray:${n3(len)} ${n3(len)};animation:ne${k} ${T}s cubic-bezier(.4,0,.2,1) ${-S}s infinite both}`;
    return `<path d="${d}" stroke="${p.wallSoft}" stroke-width="2" fill="none"/><path class="ne${k}" d="${d}" stroke="${col[r.kind]}" stroke-width="2" fill="none" stroke-linecap="round"/>`;
  }).join('\n');
  const nodes = rows.map((r, k) => {
    const t = tLevel(r.depth), c = col[r.kind];
    css += keyframes(`nn${k}`, T, [
      [0, 'opacity:.35'], [t, 'opacity:.35'], [t + 0.15, 'opacity:1'], [off, 'opacity:1'], [off + 0.6, 'opacity:.35'], [T, 'opacity:.35'],
    ]) + `.nn${k}{animation:nn${k} ${T}s ease-out ${-S}s infinite both}`;
    const y = r.y - NH / 2;
    const icon = r.kind === 'test'
      ? `<path d="M${r.x + 11} ${r.y - 1}l4 4 7-8" stroke="${c}" stroke-width="2.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>`
      : `<circle cx="${r.x + 16}" cy="${r.y}" r="4.5" fill="${c}"/>`;
    return `<g class="nn${k}"><rect x="${r.x}" y="${y}" width="${r.w}" height="${NH}" rx="10" fill="${p.card}" stroke="${c}" stroke-opacity="${r.kind === 'target' ? 1 : 0.6}" stroke-width="${r.kind === 'target' ? 2 : 1.3}"/>
<rect x="${r.x}" y="${y}" width="${r.w}" height="${NH}" rx="10" fill="${soft[r.kind]}"/>${icon}
<text class="mono" x="${r.x + 30}" y="${r.y - 3}" font-size="13.5" font-weight="600" fill="${p.text}">${esc(r.label)}</text>
<text class="mono" x="${r.x + 30}" y="${r.y + 12}" font-size="10.5" fill="${p.muted}">${esc(r.sub)}</text></g>`;
  }).join('\n');
  const legend = [['will break', p.red], ['may break', p.orange], ['test', p.green]];
  let lx = 22;
  const legendSvg = legend.map(([label, c]) => {
    const out = `<circle cx="${lx + 5}" cy="76" r="4.5" fill="${c}"/><text class="sans" x="${lx + 15}" y="80.5" font-size="12.5" fill="${p.muted}">${label}</text>`;
    lx += label.length * 6.8 + 34;
    return out;
  }).join('');
  const inner = `<text class="mono" x="22" y="34" font-size="13" fill="${p.muted}"><tspan fill="${p.gold}">$</tspan> ariadne blast-radius plural --depth 2</text>
<text class="mono" x="22" y="54" font-size="11" fill="${p.faint}">5 symbols · 3 files · run on this repository</text>
${legendSvg}
${edges}
${nodes}`;
  return svg({
    w: NW, h: H, css, body: narrowCard(p, H, inner),
    title: 'Blast radius of plural',
    desc: 'ariadne blast-radius plural --depth 2 on this repository: changing plural will break its 2 direct callers, to_markdown and check, and may break 3 functions two calls away: cmd_check, check_repository, and the test a_report_renders_as_json_markdown_and_sarif.',
  });
}

function statsNarrow(theme) {
  const p = THEMES[theme];
  const cards = [
    ['98.6–100%', ["of Ariadne's call edges", 'confirmed by a compiler'], '33 repos · 13 languages', p.gold],
    ['3 vs 9', ['median turns for an agent', 'to answer who calls what'], '44% of tokens · same accuracy', p.blue],
    ['0 of 1,200', ['references missed when', 'an agent renames'], 'with the MCP tools · 64 runs', p.green],
    ['48 of 48', ['callers left behind by a', 'rename, blocked'], 'ariadne check · 8 renames', p.red],
  ];
  const CH = 106, gap = 10;
  const H = cards.length * CH + (cards.length - 1) * gap;
  let css = '';
  const defs = `<defs><linearGradient id="shine" x1="0" x2="1"><stop offset="0" stop-color="#fff" stop-opacity="0"/><stop offset=".5" stop-color="#fff" stop-opacity="${theme === 'dark' ? 0.9 : 0.75}"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient></defs>`;
  const body = defs + cards.map(([big, cap, sub, c], i) => {
    const y = i * (CH + gap);
    const run = NW - 40 - 70;
    css += keyframes(`sh${i}`, 5, [[0, 'opacity:0;transform:translateX(0)'], [0.2, 'opacity:1;transform:translateX(0)'], [1.6, `opacity:1;transform:translateX(${run}px)`], [1.8, `opacity:0;transform:translateX(${run}px)`], [5, `opacity:0;transform:translateX(${run}px)`]]);
    css += `.sh${i}{opacity:0;animation:sh${i} 5s cubic-bezier(.4,0,.2,1) ${n3(-5 + i * 0.45)}s infinite both}`;
    return `<rect x=".5" y="${y + 0.5}" width="${NW - 1}" height="${CH - 1}" rx="16" fill="${p.bg}" stroke="${p.border}"/>
<rect x="20" y="${y + 18}" width="${NW - 40}" height="3" rx="1.5" fill="${c}"/>
<rect class="sh${i} rm-hide" x="20" y="${y + 17}" width="70" height="5" rx="2.5" fill="url(#shine)"/>
<text class="sans" x="20" y="${y + 64}" font-size="34" font-weight="700" fill="${p.text}" letter-spacing="-0.5">${esc(big)}</text>
<text class="mono" x="20" y="${y + 88}" font-size="11" fill="${p.muted}">${esc(sub)}</text>
<text class="sans" x="236" y="${y + 54}" font-size="14" fill="${p.text}">${esc(cap[0])}</text>
<text class="sans" x="236" y="${y + 74}" font-size="14" fill="${p.text}">${esc(cap[1])}</text>`;
  }).join('\n');
  return svg({
    w: NW, h: H, css, body,
    title: 'What has been measured',
    desc: 'Call edges: 98.6% to 100% precision against compilers over 33 repositories in all 13 languages. An agent answers in 3 turns instead of 9 with 44% of the tokens and the same accuracy. 0 of 1,200 references missed in renames with the MCP tools over 64 runs. ariadne check blocked 48 of 48 callers left behind.',
  });
}

function pipelineNarrow(theme) {
  const p = THEMES[theme];
  const stages = [
    ['Parse', 'tree-sitter'], ['Store', 'SQLite'], ['Resolve', 'imports → calls'],
    ['Graph', 'petgraph'], ['Query', 'impact · trace'], ['Serve', 'MCP · LSP · CLI'],
  ];
  const T = 6.5, t0 = 0.4, travel = 4.8, S = t0 + travel + 0.1;
  const top = 62, step = 56, ch = 44, lx = 32;
  const ys = stages.map((_, i) => top + i * step + ch / 2);
  const H = top + stages.length * step + 2;
  const y0 = ys[0], y1 = ys[ys.length - 1];
  const tAtY = (y) => t0 + ((y - y0) / (y1 - y0)) * travel;
  let css = keyframes('dot', T, [
    [0, 'opacity:0;transform:translateY(0)'], [t0, 'opacity:1;transform:translateY(0)'],
    [t0 + travel, `opacity:1;transform:translateY(${n3(y1 - y0)}px)`], [t0 + travel + 0.4, `opacity:0;transform:translateY(${n3(y1 - y0)}px)`],
    [T, `opacity:0;transform:translateY(${n3(y1 - y0)}px)`],
  ]) + `.dot{opacity:0;animation:dot ${T}s linear ${-S}s infinite both}`;
  css += keyframes('fill', T, [
    [0, 'transform:scaleY(0)'], [t0, 'transform:scaleY(0)'], [t0 + travel, 'transform:scaleY(1)'], [T - 0.4, 'transform:scaleY(1);opacity:1'], [T, 'transform:scaleY(1);opacity:0'],
  ]) + `.fill{transform-box:fill-box;transform-origin:center top;animation:fill ${T}s linear ${-S}s infinite both}`;
  const cards = stages.map(([h, sub], i) => {
    const y = ys[i] - ch / 2, t = tAtY(ys[i]);
    css += keyframes(`st${i}`, T, [
      [0, `stroke:${p.border}`], [t - 0.1, `stroke:${p.border}`], [t + 0.1, `stroke:${p.goldHi}`], [t + 0.8, `stroke:${p.gold}`], [T - 0.4, `stroke:${p.gold}`], [T, `stroke:${p.border}`],
    ]) + `.st${i}{stroke:${p.gold};animation:st${i} ${T}s linear ${-S}s infinite both}`;
    css += keyframes(`gl${i}`, T, [
      [0, 'opacity:0'], [t - 0.1, 'opacity:0'], [t + 0.1, 'opacity:1'], [t + 1.2, 'opacity:.35'], [T - 0.4, 'opacity:.35'], [T, 'opacity:0'],
    ]) + `.gl${i}{opacity:.35;animation:gl${i} ${T}s linear ${-S}s infinite both}`;
    return `<rect class="gl${i}" x="56" y="${y}" width="${NW - 76}" height="${ch}" rx="12" fill="${p.goldSoft}"/>
<rect class="st${i}" x="56" y="${y}" width="${NW - 76}" height="${ch}" rx="12" fill="none" stroke="${p.border}" stroke-width="1.5"/>
<text class="mono" x="72" y="${ys[i] + 5}" font-size="12" fill="${p.gold}" letter-spacing="1.2">0${i + 1}</text>
<text class="sans" x="102" y="${ys[i] + 6.5}" font-size="18" font-weight="600" fill="${p.text}">${h}</text>
<text class="mono" x="${NW - 34}" y="${ys[i] + 5}" font-size="12" fill="${p.muted}" text-anchor="end">${esc(sub)}</text>
<circle cx="${lx}" cy="${ys[i]}" r="4" fill="${p.bg}" stroke="${p.wall}" stroke-width="1.5"/>`;
  }).join('\n');
  const body = `<defs><filter id="glow" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="3" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs>
<rect x=".5" y=".5" width="${NW - 1}" height="${H - 1}" rx="16" fill="${p.bg}" stroke="${p.border}"/>
<text class="mono" x="22" y="36" font-size="11.5" letter-spacing="2" fill="${p.muted}">HOW AN INDEX IS BUILT AND ANSWERED</text>
<path d="M${lx} ${y0}V${y1}" stroke="${p.wallSoft}" stroke-width="2"/>
<path class="fill" d="M${lx} ${y0}V${y1}" stroke="${p.gold}" stroke-width="2"/>
${cards}
<circle class="dot rm-hide" cx="${lx}" cy="${y0}" r="5.5" fill="${p.goldHi}" filter="url(#glow)"/>`;
  return svg({
    w: NW, h: H, css, body,
    title: 'How Ariadne works',
    desc: 'Six stages: parse with tree-sitter, store in SQLite, resolve imports and calls, build an in-memory petgraph, answer queries such as impact and trace, and serve them over MCP, LSP, the CLI and a dashboard.',
  });
}

function languagesNarrow(theme) {
  const p = THEMES[theme];
  const langs = [
    ['Rust', '#DEA584'], ['TypeScript', '#3178C6'], ['JavaScript', '#F1E05A'], ['Python', '#3572A5'], ['Go', '#00ADD8'],
    ['Java', '#B07219'], ['C#', '#178600'], ['Ruby', '#CC342D'], ['PHP', '#4F5D95'], ['C', '#A8B9CC'],
    ['C++', '#F34B7D'], ['Kotlin', '#A97BFF'], ['Swift', '#F05138'], ['+ your own, as WASM', null],
  ];
  // Fill rows greedily, then centre each.
  const chipW = ([n, c]) => n.length * 8.6 + (c ? 42 : 28);
  const rows = [[]];
  let used = 0;
  for (const l of langs) {
    const w = chipW(l);
    if (rows[rows.length - 1].length && used + 8 + w > NW - 8) { rows.push([]); used = 0; }
    used += (rows[rows.length - 1].length ? 8 : 0) + w;
    rows[rows.length - 1].push(l);
  }
  const H = rows.length * 48 + 4;
  const LT = 7;
  let css = '';
  let k = 0;
  const body = rows.map((row, r) => {
    const total = row.reduce((s, l) => s + chipW(l), 0) + (row.length - 1) * 8;
    let x = (NW - total) / 2;
    return row.map(([name, c]) => {
      const w = chipW([name, c]), y = 4 + r * 48;
      if (c) {
        const t = 0.3 + k * 0.3;
        css += keyframes(`hl${k}`, LT, [[0, 'opacity:0;transform:scale(1)'], [t, 'opacity:0;transform:scale(1)'], [t + 0.05, 'opacity:.7;transform:scale(1)'], [t + 1.1, 'opacity:0;transform:scale(2.8)'], [LT, 'opacity:0;transform:scale(2.8)']]);
        css += `.hl${k}{opacity:0;animation:hl${k} ${LT}s ease-out infinite both}`;
      }
      const out = `<g><rect x="${n3(x)}" y="${y}" width="${n3(w)}" height="40" rx="20" fill="${c ? p.card : 'none'}" stroke="${c ? p.border : p.wall}" ${c ? '' : 'stroke-dasharray="4 4"'}/>
${c ? `<circle class="hl${k} pivot rm-hide" cx="${n3(x + 20)}" cy="${y + 20}" r="5.5" fill="none" stroke="${c}" stroke-width="1.5"/><circle cx="${n3(x + 20)}" cy="${y + 20}" r="5.5" fill="${c}"/>` : ''}
<text class="sans" x="${n3(x + (c ? 32 : 14))}" y="${y + 25.5}" font-size="15" font-weight="${c ? 600 : 400}" fill="${c ? p.text : p.muted}">${esc(name)}</text></g>`;
      x += w + 8;
      k++;
      return out;
    }).join('\n');
  }).join('\n');
  return svg({
    w: NW, h: H, css, body,
    title: 'Thirteen languages',
    desc: 'Rust, TypeScript, JavaScript, Python, Go, Java, C#, Ruby, PHP, C, C++, Kotlin and Swift, each checked against a compiler, plus parser plugins compiled to WebAssembly.',
  });
}

/** Title, subtitle lines and a legend row for a narrow chart; returns [svg, y below it]. */
function narrowHead(p, titleLines, subLines, legend) {
  let y = 32, out = '';
  for (const t of titleLines) { out += `<text class="sans" x="20" y="${y}" font-size="15.5" font-weight="600" fill="${p.text}">${esc(t)}</text>`; y += 21; }
  y += 1;
  for (const t of subLines) { out += `<text class="sans" x="20" y="${y}" font-size="12.5" fill="${p.muted}">${esc(t)}</text>`; y += 18; }
  if (legend.length) {
    y += 8;
    let x = 20;
    for (const [label, col] of legend) {
      out += `<circle cx="${x + 5}" cy="${y - 4}" r="4.5" fill="${col}"/><text class="sans" x="${x + 15}" y="${y}" font-size="12.5" fill="${p.muted}">${esc(label)}</text>`;
      x += label.length * 6.9 + 36;
    }
    y += 6;
  }
  return [out, y];
}

function accuracyNarrow(theme) {
  const p = THEMES[theme], k = CHART[theme];
  const rows = [
    ['Go', 100.0, 100.0], ['PHP', 100.0, 100.0], ['C++', 100.0, 99.8], ['C', 100.0, 99.7], ['Python', 99.7, 98.1],
    ['Rust', 99.9, 97.9], ['Java', 100.0, 97.9], ['Ruby', 100.0, 97.1], ['Kotlin', 99.9, 96.1], ['Swift', 100.0, 95.7],
    ['C#', 100.0, 94.3], ['JavaScript', 100.0, 92.8], ['TypeScript', 99.7, 85.4],
  ];
  const [head, below] = narrowHead(p, ['Call edges vs. each language’s compiler'], ['Precision and recall, 13 pinned repositories'], [['Precision', k.s1], ['Recall', k.s2]]);
  const x0 = 112, x1 = 436, lo = 75, hi = 100, RH = 25, T = 10, S = 4;
  const top = below + 46;
  const X = (v) => x0 + ((v - lo) / (hi - lo)) * (x1 - x0);
  const H = top + rows.length * RH + 26;
  let css = '';
  const grid = [75, 80, 85, 90, 95, 100].map((v) => `<path d="M${n3(X(v))} ${top - 14}V${top + rows.length * RH - 10}" stroke="${k.grid}"/>
<text class="mono" x="${n3(X(v))}" y="${top + rows.length * RH + 8}" font-size="10.5" fill="${p.muted}" text-anchor="middle">${v}%</text>`).join('');
  const target = (v, label, yy, anchor) => `<path d="M${n3(X(v))} ${yy + 5}V${top + rows.length * RH - 10}" stroke="${p.muted}" stroke-opacity=".7" stroke-dasharray="3 4"/>
<text class="mono" x="${n3(X(v) + (anchor === 'end' ? -5 : 5))}" y="${yy}" font-size="10.5" fill="${p.muted}" text-anchor="${anchor}">${label}</text>`;
  const body = rows.map(([lang, prec, rec], i) => {
    const y = top + i * RH, on = 0.3 + i * 0.07;
    for (const [cls, v, lag] of [[`r${i}`, rec, 0], [`q${i}`, prec, 0.15]]) {
      css += keyframes(cls, T, [
        [0, `opacity:0;transform:translateX(${n3(X(lo) - X(v))}px)`], [on + lag, `opacity:0;transform:translateX(${n3(X(lo) - X(v))}px)`],
        [on + lag + 0.2, `opacity:1;transform:translateX(${n3((X(lo) - X(v)) * 0.7)}px)`], [on + lag + 1.2, 'opacity:1;transform:translateX(0)'],
        [T - 0.6, 'opacity:1;transform:translateX(0)'], [T - 0.2, 'opacity:0;transform:translateX(0)'], [T, 'opacity:0;transform:translateX(0)'],
      ]) + `.${cls}{animation:${cls} ${T}s cubic-bezier(.2,.7,.2,1) ${-S}s infinite both}`;
    }
    css += keyframes(`l${i}`, T, [[0, 'opacity:0'], [on + 1.2, 'opacity:0'], [on + 1.5, 'opacity:1'], [T - 0.6, 'opacity:1'], [T - 0.2, 'opacity:0'], [T, 'opacity:0']]) +
      `.l${i}{animation:l${i} ${T}s linear ${-S}s infinite both}`;
    const note = rec < 90 ? `<g class="l${i}"><text class="sans" x="${n3(X(rec) - 10)}" y="${y + 4}" font-size="11.5" fill="${p.text}" text-anchor="end">recall ${rec}%</text></g>` : '';
    return `<text class="sans" x="20" y="${y + 4.5}" font-size="13" font-weight="600" fill="${p.text}">${esc(lang)}</text>
<path class="l${i}" d="M${n3(X(rec))} ${y}H${n3(X(prec))}" stroke="${k.quiet}" stroke-width="2"/>
<circle class="r${i}" cx="${n3(X(rec))}" cy="${y}" r="5" fill="${k.s2}" stroke="${k.ring}" stroke-width="2"/>
<circle class="q${i}" cx="${n3(X(prec))}" cy="${y}" r="5" fill="${k.s1}" stroke="${k.ring}" stroke-width="2"/>${note}`;
  }).join('\n');
  const inner = `${head}${grid}${target(80, 'recall target 80%', top - 34, 'start')}${target(98, 'precision target 98%', top - 20, 'end')}${body}`;
  return svg({
    w: NW, h: H, css, body: narrowCard(p, H, inner),
    title: 'Accuracy by language',
    desc: `Precision and recall of Ariadne's call edges against each language's compiler. ${rows.map(([l, pr, rc]) => `${l}: precision ${pr}%, recall ${rc}%`).join('; ')}.`,
  });
}

function scaleNarrow(theme) {
  const p = THEMES[theme], k = CHART[theme];
  const rows = [['axum', '490 files', 0.7, 0.7], ['django', '7,085 files', 11.2, 0.8], ['rust-lang/rust', '63,255 files', 65.4, 1.1]];
  const [head, below] = narrowHead(p, ['Indexing grows with the repository.', 'Answers stay near a millisecond.'], ['Three pinned repositories, release build'], []);
  const T = 9, S = 3, x0 = 150, x1 = 380, RH = 40, BH = 18;
  const panels = [
    { title: 'Cold index', max: 70, ticks: [0, 20, 40, 60], unit: 's', col: 2 },
    { title: 'MCP query, median', max: 1.2, ticks: [0, 0.5, 1], unit: 'ms', col: 3 },
  ];
  let y = below + 30;
  let css = '', inner = head;
  panels.forEach((pn, pi) => {
    const X = (v) => x0 + (v / pn.max) * (x1 - x0);
    inner += `<text class="sans" x="20" y="${y}" font-size="13.5" font-weight="600" fill="${p.text}">${pn.title}</text>`;
    const top = y + 30;
    inner += pn.ticks.map((v) => `<path d="M${n3(X(v))} ${top - 14}V${top + rows.length * RH - 16}" stroke="${v === 0 ? k.axis : k.grid}"/>
<text class="mono" x="${n3(X(v))}" y="${top + rows.length * RH - 2}" font-size="10.5" fill="${p.muted}" text-anchor="middle">${v} ${pn.unit}</text>`).join('');
    rows.forEach((r, i) => {
      const v = r[pn.col], yy = top + i * RH, name = `b${pi}${i}`;
      css = growBar(name, T, S, 0.3 + i * 0.15 + pi * 0.2, css);
      const w = Math.max(2, X(v) - X(0));
      inner += `<text class="sans" x="20" y="${yy}" font-size="13" font-weight="600" fill="${p.text}">${esc(r[0])}</text>
<text class="mono" x="20" y="${yy + 14}" font-size="10.5" fill="${p.muted}">${esc(r[1])}</text>
${hbar(X(0), yy - 12, w, BH, k.s1, name)}
<text class="mono" x="${n3(X(0) + w + 7)}" y="${yy + 1.5}" font-size="12" fill="${p.text}">${v} ${pn.unit}</text>`;
    });
    y = top + rows.length * RH + 30;
  });
  const H = y - 8;
  return svg({
    w: NW, h: H, css, body: narrowCard(p, H, inner),
    title: 'Index and query time at three repository sizes',
    desc: `Cold index time and median MCP query time. ${rows.map(([n, f, c, q]) => `${n} (${f}): cold index ${c} s, query ${q} ms`).join('; ')}.`,
  });
}

function agentBenchNarrow(theme) {
  const p = THEMES[theme], k = CHART[theme];
  const panels = [
    { title: 'Turns, median', max: 10, ticks: [0, 5, 10], fmt: (v) => String(v), a: 3, b: 9 },
    { title: 'Billed tokens, 14 hardest tasks', max: 120000, ticks: [0, 50000, 100000], fmt: (v) => v.toLocaleString('en-US'), tick: (v) => (v ? `${v / 1000}K` : '0'), a: 31009, b: 116112 },
    { title: 'Accuracy of the answers', max: 1, ticks: [0, 0.5, 1], fmt: (v) => v.toFixed(3), tick: (v) => String(v), a: 0.924, b: 0.918 },
  ];
  const [head, below] = narrowHead(p, ['Fewer turns and tokens, same accuracy'], ['One coding agent, 30 structural questions,', 'six repositories, two model tiers'], [['With Ariadne', k.s1], ['Text search only', k.quiet]]);
  const T = 9, S = 3, x0 = 20, x1 = 360, BH = 20;
  let y = below + 26, css = '', inner = head;
  panels.forEach((pn, pi) => {
    const X = (v) => x0 + (v / pn.max) * (x1 - x0);
    inner += `<text class="sans" x="${x0}" y="${y}" font-size="13.5" font-weight="600" fill="${p.text}">${esc(pn.title)}</text>`;
    const top = y + 14;
    inner += pn.ticks.map((v) => `<path d="M${n3(X(v))} ${top}V${top + 58}" stroke="${v === 0 ? k.axis : k.grid}"/>
<text class="mono" x="${n3(X(v))}" y="${top + 72}" font-size="10.5" fill="${p.muted}" text-anchor="middle">${(pn.tick || String)(v)}</text>`).join('');
    [[pn.a, k.s1], [pn.b, k.quiet]].forEach(([v, col], i) => {
      const yy = top + 4 + i * 28, name = `g${pi}${i}`;
      css = growBar(name, T, S, 0.3 + pi * 0.2 + i * 0.12, css);
      const w = Math.max(2, X(v) - X(0));
      inner += `${hbar(X(0), yy, w, BH, col, name)}
<text class="mono" x="${n3(X(0) + w + 7)}" y="${yy + 14.5}" font-size="12" fill="${p.text}">${pn.fmt(v)}</text>`;
    });
    y = top + 106;
  });
  const H = y - 16;
  return svg({
    w: NW, h: H, css, body: narrowCard(p, H, inner),
    title: 'An agent with and without Ariadne',
    desc: 'Median turns: 3 with Ariadne, 9 with text search only. Median billed tokens on the 14 hardest tasks: 31,009 against 116,112. Accuracy of the answers: 0.924 against 0.918.',
  });
}

// ---------------------------------------------------------------------------

mkdirSync(OUT, { recursive: true });
const files = {
  'check-demo.svg': terminal(),
  'check-demo-mobile.svg': terminal(true),
  'agent-demo.svg': agentDemo(),
  'agent-demo-mobile.svg': agentDemo(true),
};
for (const theme of ['dark', 'light']) {
  files[`hero-${theme}.svg`] = hero(theme);
  files[`blast-radius-${theme}.svg`] = blast(theme);
  files[`pipeline-${theme}.svg`] = pipeline(theme);
  files[`stats-${theme}.svg`] = stats(theme);
  files[`languages-${theme}.svg`] = languages(theme);
  files[`divider-${theme}.svg`] = divider(theme);
  files[`accuracy-${theme}.svg`] = accuracy(theme);
  files[`scale-${theme}.svg`] = scale(theme);
  files[`agent-bench-${theme}.svg`] = agentBench(theme);
  files[`hero-mobile-${theme}.svg`] = hero(theme, true);
  files[`blast-radius-mobile-${theme}.svg`] = blastNarrow(theme);
  files[`stats-mobile-${theme}.svg`] = statsNarrow(theme);
  files[`pipeline-mobile-${theme}.svg`] = pipelineNarrow(theme);
  files[`languages-mobile-${theme}.svg`] = languagesNarrow(theme);
  files[`accuracy-mobile-${theme}.svg`] = accuracyNarrow(theme);
  files[`scale-mobile-${theme}.svg`] = scaleNarrow(theme);
  files[`agent-bench-mobile-${theme}.svg`] = agentBenchNarrow(theme);
}
for (const [name, content] of Object.entries(files)) {
  writeFileSync(join(OUT, name), content);
  console.log(`${String(content.length).padStart(7)}  docs/assets/readme/${name}`);
}
