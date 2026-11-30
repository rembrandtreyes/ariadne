// End-to-end checks for the dashboard: every route renders cleanly at phone, side-pane and laptop widths in
// both themes, keyboard paths work, source text survives highlighting exactly, hostile names stay inert,
// and pages pass axe with no serious or critical violations. Run via ./run.sh.
const { test, before, after } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const http = require('node:http');
const { chromium } = require('playwright');

const BASE = process.env.ARIADNE_URL || 'http://127.0.0.1:1347';
const AXE = process.env.AXE_PATH || (() => { try { return require.resolve('axe-core/axe.min.js'); } catch (_) { return null; } })();
const WIDTHS = [400, 720, 1440];
let browser;
let ids = {};

async function api(path) {
  const r = await fetch(BASE + path);
  assert.equal(r.status, 200, `${path} -> ${r.status}`);
  return r.json();
}

before(async () => {
  browser = await chromium.launch();
  const ov = await api('/api/overview?scope=prod');
  const arch = await api('/api/architecture?scope=prod');
  const sym = ov.most_depended_on[0];
  const search = await api('/api/search?q=resolve_calls&limit=5');
  ids = { symbol: sym.id, plan: (search.find(s => s.name === 'resolve_calls') || search[0] || sym).id, module: arch.modules[0].name, file: ov.hotspots[0] ? ov.hotspots[0].path : null };
});
after(async () => { if (browser) await browser.close(); });

async function open(hash, { width = 1440, theme = 'dark', bypassCSP = false } = {}) {
  // bypassCSP only for the axe test: the dashboard's CSP (correctly) blocks injected scripts.
  const ctx = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: theme, bypassCSP });
  const page = await ctx.newPage();
  const errors = [];
  page.on('pageerror', e => errors.push(`pageerror: ${e.message}`));
  page.on('console', m => { if (m.type() === 'error') errors.push(`console: ${m.text()}`); });
  await page.goto(BASE + '/' + hash, { waitUntil: 'networkidle' });
  await page.waitForSelector('main h1', { timeout: 15000 });
  await page.waitForTimeout(250);
  return { ctx, page, errors };
}

function routes() {
  return [
    '#/', '#/map', `#/map?sel=module:${encodeURIComponent(ids.module)}`,
    ...(ids.file ? [`#/?sel=file:${encodeURIComponent(ids.file)}`] : []),
    `#/symbol/${ids.symbol}`, '#/impact', `#/impact/${ids.plan}`,
    '#/health', '#/health/gods', '#/health/cycles', '#/health/unreachable', '#/health/cochange',
    '#/no-such-view',
  ];
}

test('every route renders without errors or horizontal overflow, at 3 widths and 2 themes', async () => {
  for (const hash of routes()) {
    for (const width of WIDTHS) {
      for (const theme of width === 1440 ? ['dark', 'light'] : ['dark']) {
        const { ctx, page, errors } = await open(hash, { width, theme });
        const overflow = await page.evaluate(() => {
          const m = document.querySelector('main');
          const mapOnly = !!document.querySelector('.mapwrap');
          return { doc: document.documentElement.scrollWidth - innerWidth, main: mapOnly ? 0 : m.scrollWidth - m.clientWidth };
        });
        const alert = await page.$('[role="alert"]');
        assert.deepEqual(errors, [], `${hash} @${width} ${theme}: ${errors.join('; ')}`);
        assert.ok(overflow.doc <= 0 && overflow.main <= 0, `${hash} @${width}: overflow ${JSON.stringify(overflow)}`);
        if (hash !== '#/no-such-view') assert.equal(alert, null, `${hash} @${width}: shows an error state`);
        await ctx.close();
      }
    }
  }
});

test('security headers and Host allowlist', async () => {
  const r = await fetch(BASE + '/');
  const csp = r.headers.get('content-security-policy') || '';
  assert.match(csp, /script-src 'self'/);
  assert.match(csp, /frame-ancestors 'none'/);
  assert.equal(r.headers.get('x-content-type-options'), 'nosniff');
  const url = new URL(BASE);
  const status = await new Promise((resolve, reject) => {
    const req = http.request({ host: url.hostname, port: url.port, path: '/api/stats', headers: { Host: `attacker.example:${url.port}` } }, res => { res.resume(); resolve(res.statusCode); });
    req.on('error', reject); req.end();
  });
  assert.equal(status, 421, 'foreign Host must be rejected');
});

test('hostile file and directory names render as text and never execute', async () => {
  for (const hash of ['#/', '#/map', '#/health/unreachable', '#/health/hotspots']) {
    const { ctx, page, errors } = await open(hash);
    // Click every module block and ranked row we can find: v2 executed script on click.
    for (const el of await page.$$('.map .blk, .rank a')) { await el.click().catch(() => {}); }
    await page.waitForTimeout(200);
    assert.equal(await page.evaluate(() => window.__pwned), undefined, `${hash}: injected script ran`);
    assert.deepEqual(errors.filter(e => !/404/.test(e)), [], errors.join('; '));
    await ctx.close();
  }
  const r = await fetch(BASE + '/api/search?q=evil&limit=5').then(x => x.json());
  if (r[0]) {
    const { ctx, page } = await open(`#/symbol/${r[0].id}`);
    assert.equal(await page.evaluate(() => window.__pwned), undefined);
    await ctx.close();
  }
});

test('source highlighting preserves every character', async () => {
  const src = await api(`/api/source?id=${ids.plan}&context=0`);
  const { ctx, page } = await open(`#/symbol/${ids.plan}`);
  const more = await page.$('.code .more button');
  if (more) await more.click();
  const lines = await page.$$eval('.code .ln', els => els.map(e => e.textContent));
  const expected = src.code.split('\n');
  assert.ok(lines.length > 0, 'no source lines rendered');
  lines.forEach((l, i) => assert.equal(l, expected[i], `line ${i + 1}`));
  await ctx.close();
});

test('keyboard: palette, view shortcuts, inspector, terms, shortcuts dialog', async () => {
  const { ctx, page, errors } = await open('#/');
  await page.keyboard.press('Control+k');
  await page.waitForSelector('[role="combobox"]');
  await page.keyboard.type('resolve_calls');
  await page.waitForSelector('[role="option"] >> text=resolve_calls', { timeout: 8000 });
  for (let i = 0; i < 20; i++) {
    const sel = await page.$eval('[role="option"][aria-selected="true"]', e => e.textContent).catch(() => '');
    if (/resolve_calls/.test(sel) && /function|method/.test(sel)) break;
    await page.keyboard.press('ArrowDown');
  }
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => location.hash.startsWith('#/symbol/'));
  await page.waitForSelector('h1.sym');
  assert.match(await page.textContent('h1'), /resolve_calls/);

  await page.keyboard.press('g'); await page.keyboard.press('m');
  await page.waitForFunction(() => location.hash === '#/map');
  await page.keyboard.press('Tab');
  await page.goto(BASE + `/#/map?sel=module:${encodeURIComponent(ids.module)}`);
  await page.waitForSelector('.insp h2');
  await page.locator('main h1').click();
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !location.hash.includes('sel='));

  await page.goto(BASE + '/#/');
  await page.waitForSelector('.term-btn');
  const term = page.locator('.term-btn').first();
  await term.click();
  await page.waitForSelector('.pop[role="dialog"]');
  await page.keyboard.press('Escape');
  await page.waitForSelector('.pop[role="dialog"]', { state: 'detached' });
  assert.equal(await page.evaluate(() => document.activeElement.classList.contains('term-btn')), true, 'focus returns to the term');

  await page.locator('main h1').click();
  await page.keyboard.press('?');
  await page.waitForSelector('[role="dialog"][aria-label="Keyboard shortcuts"]');
  await page.keyboard.press('Escape');
  await page.waitForSelector('[role="dialog"][aria-label="Keyboard shortcuts"]', { state: 'detached' });
  assert.deepEqual(errors, []);
  await ctx.close();
});

test('scope switch changes counts and persists', async () => {
  const { ctx, page } = await open('#/');
  // Caller counts depend on scope; hotspot and resolution figures are production-only by definition.
  const prodText = await page.textContent('.g3');
  await page.click('.seg button:has-text("With tests")');
  await page.waitForTimeout(600);
  assert.notEqual(await page.textContent('.g3'), prodText, 'caller counts should change with scope');
  await page.reload({ waitUntil: 'networkidle' });
  assert.equal(await page.getAttribute('.seg button:has-text("With tests")', 'aria-pressed'), 'true');
  await ctx.close();
});

test('accessibility: no serious or critical axe violations', { skip: !AXE && 'axe-core not installed (npm ci)' }, async () => {
  const source = fs.readFileSync(AXE, 'utf8');
  for (const hash of ['#/', '#/map', `#/symbol/${ids.symbol}`, `#/impact/${ids.plan}`, '#/health']) {
    for (const theme of ['dark', 'light']) {
      const { ctx, page } = await open(hash, { theme, bypassCSP: true });
      await page.addScriptTag({ content: source });
      const res = await page.evaluate(async () => (await window.axe.run(document, { resultTypes: ['violations'] })).violations
        .filter(v => v.impact === 'serious' || v.impact === 'critical')
        .map(v => `${v.id} (${v.impact}): ${v.nodes.slice(0, 3).map(n => n.target.join(' ')).join(' | ')}`));
      assert.deepEqual(res, [], `${hash} ${theme}`);
      await ctx.close();
    }
  }
});
