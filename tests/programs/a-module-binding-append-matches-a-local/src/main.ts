// An accumulator kept in a module binding or a field is appended through its
// slot: the load takes the slot's reference, the append may write in place,
// and the store gives nothing back (`own::taking`). Every arm must answer as
// node does, and as the local accumulator in `localAppend`, the control, does.
//
// What could go wrong with a take is anything reaching the slot between the
// load and the store: a callee that writes the binding (JavaScript has read
// the old value already, so the append is onto that), one that keeps what the
// binding holds (an in-place append would change the string it kept), and a
// reader that kept the string in a local across the append.

function piece(seed: number, i: number): string {
  const units = "ab\"c\\d☺e";
  return units.charAt(((seed + i * 7) >>> 0) % units.length) + String(i % 10);
}

// The control: the same appends on a local.
export function localAppend(seed: number): string {
  let local = "<";
  for (let i = 0; i < 40; i++) local += piece(seed, i);
  return local;
}

let text = "";

export function moduleAppend(seed: number): string {
  text = "<";
  for (let i = 0; i < 40; i++) text += piece(seed, i);
  return text;
}

class Writer {
  out = "";

  fill(seed: number): void {
    this.out = "<";
    for (let i = 0; i < 40; i++) this.out += piece(seed, i);
  }
}

const WRITER = new Writer();

export function fieldAppend(seed: number): string {
  WRITER.fill(seed);
  return WRITER.out;
}

// `text += rewrite(i)` reads `text` before calling `rewrite`, which writes it.
function rewrite(i: number): string {
  if (i % 5 === 0) text = "#" + String(i);
  return piece(i, i);
}

export function writerOnTheRight(seed: number): string {
  text = "<" + String(seed);
  for (let i = 0; i < 12; i++) text += rewrite(i);
  return text;
}

// `text += keep(i)` with a callee that keeps the string the binding holds.
const kept: string[] = [];

function keep(i: number): string {
  if (i % 3 === 0) kept.push(text);
  return piece(i, i);
}

export function keeperOnTheRight(seed: number): string {
  kept.length = 0;
  text = "<" + String(seed);
  for (let i = 0; i < 12; i++) text += keep(i);
  return kept.join("|") + "=" + text;
}

// A local that read the binding before the append still sees the old string.
export function readerAcrossTheAppend(seed: number): string {
  text = "<" + String(seed);
  let seen = "";
  for (let i = 0; i < 8; i++) {
    const before = text;
    text += piece(seed, i);
    seen += before.length + ":" + before + ";";
  }
  return seen + text;
}

// An append made by a helper the loop calls.
function add(part: string): void {
  text += part;
}

export function appendedByACallee(seed: number): string {
  text = "<";
  for (let i = 0; i < 40; i++) add(piece(seed, i));
  return text;
}

// The binding built by appends at module scope, read by every call.
let BUILT = "";
for (let cp = 0; cp < 300; cp++) BUILT += String.fromCodePoint(cp * 97);

export function builtAtModuleScope(seed: number): string {
  const at = (seed >>> 0) % BUILT.length;
  return String(BUILT.length) + ":" + String(BUILT.charCodeAt(at)) + ":" + BUILT.slice(at, at + 4);
}
