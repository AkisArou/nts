// A module binding or a field read twice is one read only while nothing
// between the two may write it (`hir::cse`, `slot_reads_once`). Each pair
// below reads the binding, does one thing that writes it, and reads it again;
// its control does the same without the write between. Every export must
// answer as node does.
//
// The reads are a loop's bound and its units, so a second read answered by
// the first would also carry the first's bound to a shorter string, and read
// past its end.

let text = "abcdef";

function reset(seed: number): void {
  text = "abcdef".slice(0, 3 + (seed & 3)) + String(seed);
}

function sum(units: string, upTo: number): number {
  let h = 0;
  for (let k = 0; k < upTo; k++) h = (h * 31 + units.charCodeAt(k)) | 0;
  return h;
}

// A direct callee that writes the binding.
function shorten(): void {
  text = text.slice(0, 1);
}

export function directCallee(seed: number): string {
  reset(seed);
  let h = 0;
  for (let k = 0; k < text.length; k++) {
    h = (h * 31 + text.charCodeAt(k)) | 0;
    if (k === 1) shorten();
  }
  return String(h) + ":" + text;
}

export function directCalleeControl(seed: number): string {
  reset(seed);
  let h = 0;
  for (let k = 0; k < text.length; k++) {
    h = (h * 31 + text.charCodeAt(k)) | 0;
  }
  return String(h) + ":" + text;
}

// A closure handed to a function that calls it.
function each(times: number, step: (k: number) => void): void {
  for (let k = 0; k < times; k++) step(k);
}

export function closureCallee(seed: number): string {
  reset(seed);
  const before = text.length;
  each(2, (k) => {
    if (k === 1) text = "z";
  });
  return String(before) + ":" + String(text.length) + ":" + String(sum(text, text.length));
}

export function closureCalleeControl(seed: number): string {
  reset(seed);
  const before = text.length;
  each(2, (k) => {
    if (k === 3) text = "z";
  });
  return String(before) + ":" + String(text.length) + ":" + String(sum(text, text.length));
}

// An implicit `toString`, through a template and through `+`.
class Noisy {
  toString(): string {
    text = "q";
    return "noisy";
  }
}

class Quiet {
  toString(): string {
    return "quiet";
  }
}

export function implicitToString(seed: number): string {
  reset(seed);
  const before = text.length;
  const shown = `${new Noisy()}`;
  const middle = text.length;
  reset(seed);
  const added = "" + new Noisy();
  return (
    String(before) + "," + shown + "," + String(middle) + "," + added + "," +
    String(text.length) + "," + String(sum(text, text.length))
  );
}

export function implicitToStringControl(seed: number): string {
  reset(seed);
  const before = text.length;
  const shown = `${new Quiet()}`;
  const middle = text.length;
  reset(seed);
  const added = "" + new Quiet();
  return (
    String(before) + "," + shown + "," + String(middle) + "," + added + "," +
    String(text.length) + "," + String(sum(text, text.length))
  );
}

// An `await`, while another task writes the binding.
async function across(): Promise<string> {
  const before = text.length;
  await Promise.resolve(0);
  return String(before) + ":" + String(text.length) + ":" + String(sum(text, text.length));
}

export async function awaitBetween(seed: number): Promise<string> {
  reset(seed);
  const reading = across();
  text = "w";
  return reading;
}

export async function awaitBetweenControl(seed: number): Promise<string> {
  reset(seed);
  const reading = across();
  return reading;
}

// A `yield`, while the caller writes the binding between two steps.
function step(steps: Generator<number>): number {
  const result = steps.next();
  return result.done ? -1 : result.value;
}

function* lengths(): Generator<number> {
  yield text.length;
  yield text.length;
  yield sum(text, text.length);
}

export function yieldBetween(seed: number): string {
  reset(seed);
  const steps = lengths();
  const first = step(steps);
  text = "yy";
  const second = step(steps);
  const third = step(steps);
  return String(first) + "," + String(second) + "," + String(third);
}

export function yieldBetweenControl(seed: number): string {
  reset(seed);
  const steps = lengths();
  const first = step(steps);
  const second = step(steps);
  const third = step(steps);
  return String(first) + "," + String(second) + "," + String(third);
}

// A write on the loop's back edge: the bound read in the header answers the
// units read in the body only while the body writes nothing.
export function backEdgeWrite(seed: number): string {
  reset(seed);
  let h = 0;
  for (let k = 0; k < text.length; k++) {
    h = (h * 31 + text.charCodeAt(k)) | 0;
    if (k === 2) text = text.slice(0, 2);
  }
  return String(h) + ":" + text;
}

export function backEdgeWriteControl(seed: number): string {
  reset(seed);
  let h = 0;
  for (let k = 0; k < text.length; k++) {
    h = (h * 31 + text.charCodeAt(k)) | 0;
  }
  return String(h) + ":" + text;
}

// A try whose body writes the binding and then throws: the handler reads
// what the body wrote.
function writeAndThrow(seed: number): void {
  text = "t";
  if (seed >= 0) throw new Error("thrown");
}

export function throwAfterWrite(seed: number): string {
  reset(seed);
  const before = text.length;
  let after = -1;
  try {
    writeAndThrow(seed);
  } catch {
    after = sum(text, text.length) + text.length;
  }
  return String(before) + ":" + String(after);
}

export function throwAfterWriteControl(seed: number): string {
  reset(seed);
  const before = text.length;
  let after = -1;
  try {
    if (seed >= 0) throw new Error("thrown");
  } catch {
    after = sum(text, text.length) + text.length;
  }
  return String(before) + ":" + String(after);
}

// An append between two reads: the append takes the binding's string, and
// the read after it must see the new one.
export function appendBetween(seed: number): string {
  reset(seed);
  const before = text.length;
  text += "+" + String(seed);
  return String(before) + ":" + String(text.length) + ":" + String(sum(text, text.length));
}

// The same through a field, written by the method between the reads, and
// appended between them.
class Holder {
  out = "abcdef";

  shorten(): void {
    this.out = this.out.slice(0, 1);
  }

  scan(seed: number, writes: boolean): string {
    this.out = "abcdef".slice(0, 3 + (seed & 3));
    let h = 0;
    for (let k = 0; k < this.out.length; k++) {
      h = (h * 31 + this.out.charCodeAt(k)) | 0;
      if (writes && k === 1) this.shorten();
    }
    const before = this.out.length;
    this.out += "+" + String(seed);
    return String(h) + ":" + String(before) + ":" + this.out + ":" + String(this.out.length);
  }
}

export function fieldWrittenBetween(seed: number): string {
  return new Holder().scan(seed, true);
}

export function fieldWrittenBetweenControl(seed: number): string {
  return new Holder().scan(seed, false);
}
