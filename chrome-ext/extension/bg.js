// CUA Bridge (layer B). MV3 service worker: native-messaging port <-> chrome.debugger / chrome.tabs.
// Commands arrive as {id, cmd, tab, sel, ...}; every reply is {id, ok, status, ...}. Never touches tabs it was not asked to.
const PAGE_FIND = `(function(spec){
 const ROLE={button:'button,[role=button],input[type=button],input[type=submit]',textbox:'input:not([type]),input[type=text],input[type=search],textarea,[role=textbox]',checkbox:'input[type=checkbox],[role=checkbox]',combobox:'select,[role=combobox]',slider:'input[type=range],[role=slider]',group:'[role=group],fieldset',link:'a[href],[role=link]'};
 function nm(e){const a=e.getAttribute('aria-label'); if(a) return a; if(e.labels&&e.labels.length) return e.labels[0].textContent.trim();
  if(e.tagName==='INPUT'&&(e.type==='button'||e.type==='submit')) return e.value; return (e.textContent||'').trim();}
 let ctx=document, ox=0, oy=0; const frs=[];
 for(const p of (spec.path||[])){const h=ctx.querySelector(p); if(!h) return {n:0,why:'path:'+p};
  if(h.tagName==='IFRAME'||h.tagName==='FRAME'){frs.push(h); try{ctx=h.contentDocument}catch(e){return {n:0,why:'xorigin'}} if(!ctx) return {n:0,why:'xorigin'}}
  else if(h.shadowRoot){ctx=h.shadowRoot} else return {n:0,why:'nohost:'+p}}
 let c; if(spec.id) c=Array.from(ctx.querySelectorAll('[id="'+spec.id+'"]')); else if(spec.css) c=Array.from(ctx.querySelectorAll(spec.css)); else if(spec.role) c=Array.from(ctx.querySelectorAll(ROLE[spec.role]||'[role="'+spec.role+'"]')); else c=[];
 if(spec.role&&(spec.id||spec.css)) c=c.filter(e=>e.matches(ROLE[spec.role]||'[role="'+spec.role+'"]'));
 if(spec.name!=null) c=c.filter(e=>nm(e)===spec.name);
 if(spec.text!=null) c=c.filter(e=>(e.textContent||'').trim()===spec.text);
 if(spec.ancestor){const A=spec.ancestor, sel=ROLE[A.role]||'[role="'+A.role+'"]'; c=c.filter(e=>{let p=e.parentElement; while(p){ if(p.matches(sel)&&(A.name==null||nm(p)===A.name)) return true; p=p.parentElement} return false;});}
 if(c.length!==1) return {n:c.length};
 const e=c[0]; e.scrollIntoView({block:'center',inline:'center'}); for(const h of frs){const q=h.getBoundingClientRect(); ox+=q.left+h.clientLeft; oy+=q.top+h.clientTop;} const r=e.getBoundingClientRect(); window.__cua_el=e;
 return {n:1,disabled:!!e.disabled||e.getAttribute('aria-disabled')==='true',tag:e.tagName,type:e.type||null,x:Math.round(ox+r.left+r.width/2),y:Math.round(oy+r.top+r.height/2),w:r.width,h:r.height,
  value:('value' in e)?e.value:null,checked:('checked' in e)?e.checked:null,text:(e.textContent||'').trim().slice(0,200),selIndex:e.selectedIndex!=null?e.selectedIndex:null,
  nopts:e.options?e.options.length:null,rangeMin:e.min!==''&&e.min!=null?+e.min:null,rangeMax:e.max!==''&&e.max!=null?+e.max:null};
})`;
const attached = new Set(), opened = new Set();
async function dbg(tabId, method, params) { return chrome.debugger.sendCommand({ tabId }, method, params || {}); }
async function attach(tabId) {
  if (attached.has(tabId)) return;
  try { await chrome.debugger.attach({ tabId }, '1.3'); } catch (e) { if (!/already attached/i.test(String(e.message))) throw e; }
  attached.add(tabId);
  await dbg(tabId, 'Emulation.setFocusEmulationEnabled', { enabled: true }).catch(() => {});
}
chrome.debugger.onDetach.addListener(s => attached.delete(s.tabId));
async function pickTab(t) {
  const all = await chrome.tabs.query({});
  if (t == null) throw Object.assign(new Error('tab required'), { status: 'no_target' });
  let c = all;
  if (t.id != null) c = c.filter(x => x.id === t.id);
  if (t.url_contains) c = c.filter(x => (x.url || '').includes(t.url_contains));
  if (t.title_contains) c = c.filter(x => (x.title || '').includes(t.title_contains));
  if (c.length === 0) throw Object.assign(new Error('no tab'), { status: 'no_target' });
  if (c.length > 1) throw Object.assign(new Error('ambiguous tab'), { status: 'ambiguous' });
  return c[0];
}
async function ev(tabId, expr) {
  const r = await dbg(tabId, 'Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) throw new Error('page: ' + (r.exceptionDetails.exception?.description || r.exceptionDetails.text));
  return r.result.value;
}
const find = (tabId, sel) => ev(tabId, PAGE_FIND + '(' + JSON.stringify(sel) + ')');
async function mouseClick(tabId, x, y) {
  await dbg(tabId, 'Input.dispatchMouseEvent', { type: 'mouseMoved', x, y });
  await dbg(tabId, 'Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', buttons: 1, clickCount: 1 });
  await dbg(tabId, 'Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', buttons: 0, clickCount: 1 });
}
const KEYS = { ArrowDown: 40, ArrowUp: 38, ArrowLeft: 37, ArrowRight: 39, Home: 36, End: 35, Enter: 13, Tab: 9, Escape: 27, Backspace: 8, Delete: 46, ' ': 32 };
async function key(tabId, k) {
  const vk = KEYS[k] || k.toUpperCase().charCodeAt(0);
  const base = { key: k, code: k.length === 1 ? 'Key' + k.toUpperCase() : k, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk };
  await dbg(tabId, 'Input.dispatchKeyEvent', { type: 'rawKeyDown', ...base });
  await dbg(tabId, 'Input.dispatchKeyEvent', { type: 'keyUp', ...base });
}
const readBack = (tabId) => ev(tabId, '(function(e){return e?{value:("value" in e)?e.value:null,checked:("checked" in e)?e.checked:null,text:(e.textContent||"").trim().slice(0,200),selIndex:e.selectedIndex!=null?e.selectedIndex:null}:null})(window.__cua_el)');

async function handle(m) {
  if (m.cmd === 'ping') return { ok: true, status: 'ok', version: chrome.runtime.getManifest().version };
  if (m.cmd === 'tabs') {
    const all = await chrome.tabs.query({});
    return { ok: true, status: 'ok', tabs: all.map(t => ({ id: t.id, windowId: t.windowId, title: t.title, url: t.url, active: t.active })) };
  }
  // tabs this bridge opened itself (only these may be activated or closed by command)
  if (m.cmd === 'open') { const t = await chrome.tabs.create({ url: m.url, active: !!m.active, windowId: m.windowId }); opened.add(t.id); return { ok: true, status: 'ok', tab_id: t.id }; }
  const tab = await pickTab(m.tab); const id = tab.id;
  if (m.cmd === 'activate' || m.cmd === 'close') {
    if (!opened.has(id)) return { ok: false, status: 'refused_not_owned' };
    if (m.cmd === 'activate') await chrome.tabs.update(id, { active: true }); else { attached.delete(id); await chrome.tabs.remove(id); opened.delete(id); }
    return { ok: true, status: 'ok' };
  }
  if (m.cmd === 'detach') { if (attached.has(id)) { await chrome.debugger.detach({ tabId: id }).catch(() => {}); attached.delete(id); } return { ok: true, status: 'ok' }; }
  await attach(id);
  if (m.cmd === 'eval') return { ok: true, status: 'ok', value: await ev(id, m.expr) };
  if (m.cmd === 'read') { const f = await find(id, m.sel); if (f.n !== 1) return { ok: false, status: f.n === 0 ? 'no_target' : 'ambiguous', n: f.n }; return { ok: true, status: 'ok', ...f }; }
  if (m.cmd === 'act') {
    const f = await find(id, m.sel);
    if (f.n === 0) return { ok: false, status: 'no_target', why: f.why };
    if (f.n > 1) return { ok: false, status: 'ambiguous', n: f.n };
    if (f.disabled) return { ok: false, status: 'refused_disabled' };
    const op = m.op;
    if (op === 'click') await mouseClick(id, f.x, f.y);
    else if (op === 'check') {
      const want = m.value === 'true' || m.value === true;
      if (f.checked !== want) await mouseClick(id, f.x, f.y);
    } else if (op === 'fill') {
      if (f.type === 'range') {
        // trusted keyboard: Home, then step with ArrowRight
        await ev(id, 'window.__cua_el.focus()'); await key(id, 'Home');
        const want = parseInt(m.value, 10), lo = f.rangeMin ?? 0;
        for (let i = 0; i < want - lo; i++) await key(id, 'ArrowRight');
      } else {
        await ev(id, 'window.__cua_el.focus(); window.__cua_el.select && window.__cua_el.select()');
        if (m.value === '') await key(id, 'Backspace'); else await dbg(id, 'Input.insertText', { text: m.value });
      }
    } else if (op === 'select') {
      // native <select>: trusted arrow keys on the focused, closed control (a popup is a separate widget CDP cannot click)
      const idx = await ev(id, '(function(e,v){return Array.from(e.options).findIndex(o=>o.value===v||o.text===v)})(window.__cua_el,' + JSON.stringify(m.value) + ')');
      if (idx < 0) return { ok: false, status: 'no_target', why: 'option' };
      await ev(id, 'window.__cua_el.focus()');
      let cur = f.selIndex; if (cur < 0) { await key(id, 'ArrowDown'); cur = (await readBack(id)).selIndex; }
      while (cur !== idx) { await key(id, cur < idx ? 'ArrowDown' : 'ArrowUp'); const nb = (await readBack(id)).selIndex; if (nb === cur) break; cur = nb; }
    } else if (op === 'key') { await ev(id, 'window.__cua_el.focus()'); for (const k of m.keys) await key(id, k); }
    else return { ok: false, status: 'bad_op' };
    return { ok: true, status: 'dispatched', after: await readBack(id) };
  }
  return { ok: false, status: 'bad_cmd' };
}
function start() {
  const port = chrome.runtime.connectNative('com.cua.bridge');
  port.onMessage.addListener(async m => {
    let r; try { r = await handle(m); } catch (e) { r = { ok: false, status: e.status || 'error', error: String(e && e.message || e) }; }
    port.postMessage({ ...r, id: m.id });
  });
  port.onDisconnect.addListener(() => setTimeout(start, 1000));
}
start();
