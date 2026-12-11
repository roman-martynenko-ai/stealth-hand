// Browser worker: Playwright (bundled Chromium, isolated profile), JSON lines on stdin/stdout.
// Same discipline as the UIA worker: resolve -> unique/enabled guard -> act -> report; verification is done
// by the caller through a separate fresh `read`, never by this worker's act result.
const { chromium } = require('playwright');
const readline = require('readline');
const path = require('path');
let ctx = null, page = null;
function loc(sel) {
  let base = page;
  for (const p of sel.path || []) if (/^iframe/i.test(p) || /^#?frm/.test(p)) base = base.frameLocator(p); // open shadow roots are pierced by CSS locators
  if (sel.id) return base.locator('[id="' + sel.id + '"]');
  if (sel.css) return base.locator(sel.css);
  let l = base.getByRole(sel.role || 'button', sel.name ? { name: sel.name, exact: true } : {});
  if (sel.ancestor) l = base.getByRole(sel.ancestor.role || 'group', { name: sel.ancestor.name, exact: true }).locator(l);
  return l;
}
async function handle(m) {
  const t0 = process.hrtime.bigint();
  const us = () => Number((process.hrtime.bigint() - t0) / 1000n);
  switch (m.cmd) {
    case 'open': {
      if (!ctx) {
        ctx = await chromium.launchPersistentContext(m.profile, { headless: m.headless !== false, viewport: { width: 1100, height: 700 } });
      }
      page = await ctx.newPage();
      await page.goto(m.url);
      return { ok: true, us: us(), version: ctx.browser() ? ctx.browser().version() : null };
    }
    case 'closeall': { if (ctx) { for (const p of ctx.pages()) await p.close(); } page = null; return { status: 'ok', us: us() }; }
    case 'use': {
      const c = ctx.pages().filter(p => m.url_contains == null || p.url().includes(m.url_contains));
      const byTitle = [];
      for (const p of c) if (m.title_contains == null || (await p.title()).includes(m.title_contains)) byTitle.push(p);
      if (byTitle.length === 0) return { status: 'no_target', us: us() };
      if (byTitle.length > 1) return { status: 'ambiguous', us: us() };
      page = byTitle[0]; return { status: 'ok', us: us() };
    }
    case 'act': {
      const l = loc(m.selector);
      const n = await l.count();
      if (n === 0) return { status: 'no_target', us: us() };
      if (n > 1) return { status: 'ambiguous', matches: n, us: us() };
      if (m.op !== 'read' && !(await l.isEnabled())) return { status: 'refused_disabled', us: us() };
      const tr = { timeout: 3000 };
      if (m.op === 'click') await l.click(tr);
      else if (m.op === 'fill') {
        const type = await l.evaluate(e => e.type);
        if (type === 'range') {
          // Playwright fill/selectOption dispatch synthetic (isTrusted=false) events; use real key input instead.
          await l.focus(tr); await page.keyboard.press('Home');
          for (let i = 0; i < parseInt(m.value, 10); i++) await page.keyboard.press('ArrowRight');
        } else await l.fill(m.value, tr);
      }
      else if (m.op === 'select') { await l.focus(tr); await page.keyboard.type(m.value); }
      else if (m.op === 'check') { if (m.value === 'true') await l.check(tr); else await l.uncheck(tr); }
      else return { status: 'unsupported', us: us() };
      return { status: 'dispatched', us: us() };
    }
    case 'read': {
      const l = loc(m.selector);
      const n = await l.count();
      if (n !== 1) return { count: n, us: us() };
      const r = await l.evaluate(e => ({ text: e.textContent, value: e.value === undefined ? null : e.value, checked: e.checked === undefined ? null : e.checked }));
      return { count: 1, ...r, us: us() };
    }
    case 'close': {
      if (ctx) await ctx.close();
      return { ok: true, us: us(), exit: true };
    }
  }
  return { error: 'unknown cmd' };
}
const rl = readline.createInterface({ input: process.stdin });
rl.on('line', async line => {
  let m; try { m = JSON.parse(line); } catch (e) { return; }
  let r; try { r = await handle(m); } catch (e) { r = { status: 'error', error: String(e).slice(0, 300) }; }
  r.id = m.id; process.stdout.write(JSON.stringify(r) + '\n');
  if (r.exit) process.exit(0);
});
