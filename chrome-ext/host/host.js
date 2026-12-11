// CUA Bridge native-messaging host. Chrome starts it (stdin/stdout = native messaging frames);
// it serves JSON lines on a named pipe for the CUA side. The first line of every pipe client must be {"auth":"<token>"}
// (token file in the instance directory, user-only ACL there); requests are forwarded to the extension and answered by id.
const net = require('net'), fs = require('fs'), path = require('path');
const BS = String.fromCharCode(92);
const NAME = process.env.CUA_BRIDGE_PIPE || 'cua-chrome-bridge';
const TOKEN = fs.readFileSync(process.env.CUA_BRIDGE_TOKEN || path.join(__dirname, 'bridge.token'), 'utf8').trim();
let nextId = 1; const waiting = new Map();
function toChrome(obj) { const b = Buffer.from(JSON.stringify(obj), 'utf8'); const h = Buffer.alloc(4); h.writeUInt32LE(b.length); process.stdout.write(Buffer.concat([h, b])); }
let buf = Buffer.alloc(0);
process.stdin.on('data', d => {
  buf = Buffer.concat([buf, d]);
  while (buf.length >= 4) {
    const n = buf.readUInt32LE(0); if (buf.length < 4 + n) break;
    const msg = JSON.parse(buf.subarray(4, 4 + n).toString('utf8')); buf = buf.subarray(4 + n);
    const w = waiting.get(msg.id); if (w) { waiting.delete(msg.id); w(msg); }
  }
});
process.stdin.on('end', () => process.exit(0));
net.createServer(sock => {
  let ok = false, acc = '';
  sock.on('error', () => {});
  sock.on('data', d => {
    acc += d.toString('utf8'); let i;
    while ((i = acc.indexOf('\n')) >= 0) {
      const line = acc.slice(0, i); acc = acc.slice(i + 1); if (!line.trim()) continue;
      let req; try { req = JSON.parse(line); } catch { sock.write('{"ok":false,"status":"bad_json"}\n'); continue; }
      if (!ok) { if (req.auth === TOKEN) { ok = true; sock.write('{"ok":true,"status":"auth"}\n'); } else sock.end('{"ok":false,"status":"unauthorized"}\n'); continue; }
      const id = nextId++, cid = req.id;
      waiting.set(id, r => { r.id = cid; sock.write(JSON.stringify(r) + '\n'); });
      toChrome({ ...req, id });
      setTimeout(() => { if (waiting.delete(id)) sock.write(JSON.stringify({ id: cid, ok: false, status: 'timeout' }) + '\n'); }, req.timeout_ms || 15000);
    }
  });
}).listen(BS + BS + '.' + BS + 'pipe' + BS + NAME);
