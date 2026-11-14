// Alternate-runner only: stitch a smoke driver onto the *exact* prefix of the
// source-verified conformance.mjs so compile() and runGuest() are not reimplemented.
import fs from 'node:fs';
import { execFileSync } from 'node:child_process';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const original = fs.readFileSync(join(root, 'tests/conformance.mjs'), 'utf8');
const marker = 'function header(source, key) {';
if (original.split(marker).length !== 2) throw Error('conformance guest-host prefix changed');

const smoke = [
  "const cases = [",
  " ['60-actor-echo.atto', 1, 2, '42\\n0\\n1\\n1\\n'],",
  " ['67-actor-two-instances.atto', 2, 2, '1\\n2\\n'],",
  "];",
  "let totalActors = 0, totalMessages = 0;",
  "for (const [filename, expectedActors, expectedMessages, expectedOut] of cases) {",
  " const source = await readFile(join(here, 'fixtures', 'pass', filename), 'utf8');",
  " const compiled = compile(source);",
  " assert.ok(compiled.ok, 'real wasm compiler failed: ' + compiled.message);",
  " const observed = [];",
  " const guest = runGuest(compiled.wasm, {onActorTrace: e => observed.push(e)});",
  " assert.ok(guest.ok, 'guest failed: ' + guest.error);",
  " const checked = verify_actor_trace(observed);",
  " assert.equal(checked.actor_count, expectedActors);",
  " assert.equal(checked.admitted, expectedMessages);",
  " assert.equal(checked.completed, expectedMessages);",
  " assert.equal(guest.stdout, expectedOut);",
  " assert.equal(guest.value, 0n);",
  " totalActors += checked.actor_count;",
  " totalMessages += checked.completed;",
  " console.log('COMPILED_GUEST_REFINEMENT_PASS fixture=' + filename +",
  "   ' actors=' + checked.actor_count + ' messages=' + checked.completed);",
  "}",
  "assert.equal(totalActors, 3);",
  "assert.equal(totalMessages, 4);",
  "console.log('SOURCE_SUBSET_GUEST_TRACE_PASS actors=3 messages=4 backend=browser-wasm');",
].join('\n') + '\n';
const temp = join(root, 'tests/_carrier_guest_smoke_generated.mjs');
try {
  fs.writeFileSync(temp, original.slice(0, original.indexOf(marker)) + smoke);
  const compiler = join(root, 'target/wasm32-unknown-unknown/release/atto_compiler.wasm');
  execFileSync(process.execPath, [temp, compiler], { stdio: 'inherit' });
} finally {
  fs.rmSync(temp, { force: true });
}
