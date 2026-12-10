// H0 bench: runs every *.spec.js in this folder with the bench's jest-compatible shim.
//   node run-tests.mjs
// Exit code 0 only when every test passed.
import { register } from 'node:module';
import { readdirSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

register('./jest-shim.mjs', import.meta.url);
await import('./jest-shim.mjs');
let ok = true;
try {
  for (const f of readdirSync('.').filter((n) => n.endsWith('.spec.js')).sort()) {
    await import(pathToFileURL(f).href);
  }
  ok = await globalThis.__runJestShim();
} catch (e) {
  console.log(`FAIL loading the tests: ${e && e.stack ? e.stack : e}`);
  ok = false;
}
process.exitCode = ok ? 0 : 1;
