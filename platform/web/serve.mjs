// Try the website on this computer: node platform/web/serve.mjs [port]
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../dist/web/', import.meta.url));
const types = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm', '.png': 'image/png', '.webmanifest': 'application/manifest+json' };
const port = Number(process.argv[2] ?? 8080);
createServer(async (q, r) => {
  const path = normalize(new URL(q.url, 'http://x').pathname);
  try {
    const file = join(root, path.endsWith('\\') || path.endsWith('/') ? 'index.html' : path);
    if (!file.startsWith(root)) throw 0;
    const data = await readFile(file);
    r.writeHead(200, { 'Content-Type': types[extname(file)] ?? 'application/octet-stream', 'Cache-Control': 'no-cache' }).end(data);
  } catch {
    r.writeHead(404).end('Not found');
  }
}).listen(port, '127.0.0.1', () => console.log(`http://localhost:${port}`));
