import { present } from "./raise.ts";

const flags: number[] = [];
let changed = 0;
let assigned = 0;

function prefix(): number {
  changed += 1;
  return 11;
}

try {
  changed = prefix();
  if (flags.length > 0) throw 1;
} catch {
  try {
    const a = prefix(), b = present(1);
    assigned = a + b;
    var hoisted = prefix();
    function local(): number { return 13; }
    var hoistedCallback = local;
    assigned += local();
  } catch {
    assigned = 99;
  }
}

try {
  if (flags.length > 0) throw 1;
} catch {
  try {
    assigned = prefix() + present(1);
  } catch {
    assigned = 98;
  }
}

const answer = flags.length + 42;
console.log("eager loaded");

function readChanged(): number { return changed; }
function readAssigned(): number { return assigned; }
function readHoisted(): number { return hoisted; }
function readHoistedCallback(): number { return hoistedCallback(); }

function ordinary(n: number): number {
  try { if (n > 0) throw n; }
  catch { try { return present(n); } catch { return 98; } }
  return n;
}

function* generator(n: number): Generator<number> {
  yield 1;
  try { if (n > 0) throw n; yield 2; }
  catch { try { yield present(n); } catch { yield 98; } }
}

function readGenerator(n: number): number {
  let sum = 0;
  for (const value of generator(n)) sum += value;
  return sum;
}

async function suspended(n: number): Promise<number> {
  const input = await Promise.resolve(n);
  try { if (input > 0) throw input; }
  catch { try { return present(input); } catch { return 98; } }
  return input;
}

async function readSuspended(n: number): Promise<number> {
  return (await suspended(n)) + 1;
}

interface Reporter { report(error: unknown): void; }
class Reporter {}
const reporter = new Reporter();

function absent(error: unknown): void {
  reporter.report(error);
}

// The missing callee's path is unreachable on the inputs to the oracle.
// expect-ir: all: count call.extern(nts_refused) in probe == 1
export function probe(n: number): number {
  try { if (flags.length > 0) throw n; }
  catch (error) { absent(error); }
  return answer + n;
}

// Keep an ordinary reachable call to the callee the inner try cannot carry.
export function live(n: number): number {
  return present(n > 20 ? 0 : n);
}

const readers = [(n: number): number => n + 1];
export async function probeLazy(n: number): Promise<number> {
  const first = await import("./late.ts");
  const second = await import("./late.ts");
  const read = readers[0];
  return first.answer() + second.answer() + (read === undefined ? n : read(n));
}
