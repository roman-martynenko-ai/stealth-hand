// Test instance only: load the unpacked extension into a Chrome started with --remote-debugging-port and --enable-unsafe-extension-debugging.
const [port, wspath, ext] = process.argv.slice(2);
const ws = new WebSocket(`ws://127.0.0.1:${port}${wspath}`);
ws.onopen = () => ws.send(JSON.stringify({ id: 1, method: 'Extensions.loadUnpacked', params: { path: ext } }));
ws.onmessage = e => { console.log(e.data); process.exit(0); };
ws.onerror = e => { console.log('ws error', e.message); process.exit(1); };
setTimeout(() => { console.log('timeout'); process.exit(2); }, 20000);
