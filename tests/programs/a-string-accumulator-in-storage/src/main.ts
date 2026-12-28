// The same append and reset through a field, a module binding, and a local.
// The saved strings must retain the old version even if the slot appends in place.
function piece(i: number): string {
  return String.fromCharCode(i & 1 ? 0x3bb : 97 + (i & 7));
}

class Writer {
  out = "";

  write(start: number, end: number): void {
    for (let i = start; i < end; i++) this.out += piece(i);
  }

  replaceWith(text: string): string {
    this.out = "replacement";
    return text;
  }

  appendWithWrite(text: string): void {
    this.out += this.replaceWith(text);
  }
}

let moduleOut = "";

function writeModule(start: number, end: number): void {
  for (let i = start; i < end; i++) moduleOut += piece(i);
}

function replaceModule(text: string): string {
  moduleOut = "replacement";
  return text;
}

export function fieldAccumulator(seed: number): string {
  const end = (seed | 0) & 31;
  const writer = new Writer();
  writer.write(0, end);
  const before = writer.out;
  writer.write(end, end + 4);
  return before + "|" + writer.out;
}

export function moduleAccumulator(seed: number): string {
  const end = (seed | 0) & 31;
  moduleOut = "";
  writeModule(0, end);
  const before = moduleOut;
  writeModule(end, end + 4);
  return before + "|" + moduleOut;
}

export function localAccumulator(seed: number): string {
  const end = (seed | 0) & 31;
  let out = "";
  for (let i = 0; i < end; i++) out += piece(i);
  const before = out;
  for (let i = end; i < end + 4; i++) out += piece(i);
  return before + "|" + out;
}

export function reentrantWrite(seed: number): string {
  const end = (seed | 0) & 31;
  const writer = new Writer();
  writer.write(0, end);
  writer.appendWithWrite("!");
  moduleOut = "";
  writeModule(0, end);
  moduleOut += replaceModule("?");
  return writer.out + "|" + moduleOut;
}

function pieceOrThrow(seed: number): string {
  if ((seed & 1) === 0) throw new Error("piece failed");
  return "!";
}

export function caughtRightHandSide(seed: number): string {
  const writer = new Writer();
  writer.write(0, 3);
  moduleOut = "";
  writeModule(0, 3);
  try {
    writer.out += pieceOrThrow(seed);
    moduleOut += pieceOrThrow(seed);
  } catch {
    return writer.out + "|" + moduleOut;
  }
  return writer.out + "|" + moduleOut;
}

export function scalarReads(seed: number): number {
  const end = (seed | 0) & 31;
  const writer = new Writer();
  moduleOut = "";
  let total = 0;
  for (let i = 0; i < end; i++) {
    writer.out += piece(i);
    moduleOut += piece(i);
    total += writer.out.length + moduleOut.charCodeAt(i);
  }
  const savedField = writer.out;
  const savedModule = moduleOut;
  writer.out += "!";
  moduleOut += "?";
  return total + savedField.length * 31 + savedModule.length;
}

export function reflectedField(seed: number): string {
  const writer = new Writer();
  writer.write(0, (seed | 0) & 31);
  return JSON.stringify(writer);
}
