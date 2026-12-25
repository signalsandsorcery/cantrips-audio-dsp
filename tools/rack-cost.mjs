// What the rack and its effects cost as wasm: the time of one block of 128 frames at 48 kHz, in Node's V8.
// Usage: node tools/rack-cost.mjs [more arguments for cargo build, such as --locked]
// Needs Node 20 or later. It opens no browser and no sound device. Run it on a machine that does nothing else.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { cpus, loadavg } from 'node:os';

// The cases of crates/cantrips/examples/rack_cost/rack_cost.rs, in its order.
const cases = [
  'an empty rack', 'delay with ping-pong', 'chorus', 'filter that sweeps', 'drive at half mix', 'tremolo',
  'the first five', 'sixteen effects', 'the first five, a fade always under way',
  'making a delay box with 3 s of memory a side, and dropping it',
  'making a delay box in memory that is new to the program, and keeping it',
  'making a delay box in memory taken at the start for 4, while others go and a chorus is made between',
  'equalizer, three bands turned', 'compressor at work', 'limiter at work', 'reverb', 'all nine',
  'duck, under a key that comes and goes', 'duck, under a silent key',
];
const RUNS = 15;
const BLOCK_NS = (128 / 48_000) * 1e9;

const run = (program, args) =>
  execFileSync(program, args, { encoding: 'utf8', maxBuffer: 2 ** 30, stdio: ['ignore', 'pipe', 'inherit'] });

// The build is cargo's own: it uses the disk, the processor and the target folder that cargo is set up for here.
console.log('Building the example rack_cost of the package cantrips for wasm32-unknown-unknown with cargo, optimized.');
const built = run('cargo', [
  'build', '--release', '--target', 'wasm32-unknown-unknown', '-p', 'cantrips', '--example', 'rack_cost',
  '--message-format=json-render-diagnostics', ...process.argv.slice(2),
]);
const wasm = built.split('\n').filter(Boolean).map((line) => JSON.parse(line))
  .filter((message) => message.reason === 'compiler-artifact' && message.target?.name === 'rack_cost')
  .flatMap((message) => message.filenames).find((file) => file.endsWith('.wasm'));
if (!wasm) throw new Error('the program was not built');
const module = new WebAssembly.Module(readFileSync(wasm));

// A figure names the commit it was built from.
const git = (...args) => {
  try {
    return run('git', args).trim();
  } catch {
    return '';
  }
};
const commit = (git('rev-parse', '--short', 'HEAD') || 'unknown') + (git('status', '--porcelain') ? ' with changes' : '');
console.log(`commit ${commit}; ${cpus()[0]?.model ?? 'unknown processor'}; Node ${process.version}; ` +
  `load ${loadavg()[0].toFixed(2)}`);
console.log(`A block is 128 frames at 48 kHz: ${(BLOCK_NS / 1e6).toFixed(3)} ms. ${RUNS} runs a case. ` +
  'A run is 2,000 blocks, 20 boxes dropped or one box kept. A figure is the mean of a run: one slow block is not seen.');

cases.forEach((name, number) => {
  // A program of its own for each case, so that none finds memory that another one left.
  const { prepare, run: once, memory } = new WebAssembly.Instance(module).exports;
  const megabytes = () => memory.buffer.byteLength / 2 ** 20;
  const units = prepare(number);
  const ready = megabytes();
  if (!units) throw new Error(`the program has no case ${number}`);
  const each = [];
  for (let n = 0; n < RUNS; n += 1) {
    const before = performance.now();
    once();
    each.push(((performance.now() - before) * 1e6) / units);
  }
  each.sort((a, b) => a - b);
  const show = (ns) => `${Math.round(ns)} ns, ${((100 * ns) / BLOCK_NS).toFixed(3)} % of a block`;
  console.log(`${name}: median ${show(each[RUNS >> 1])}; slowest run ${show(each[RUNS - 1])}`);
  // A program's memory only grows. What the case had asked its host for when it was ready, and in its runs:
  if (number >= 9 && number <= 11) {
    console.log(`  memory: ${ready.toFixed(1)} MB when ready, ${(megabytes() - ready).toFixed(1)} MB more after the runs`);
  }
});
if (new WebAssembly.Instance(module).exports.prepare(cases.length)) {
  throw new Error('the program has more cases than this list');
}
