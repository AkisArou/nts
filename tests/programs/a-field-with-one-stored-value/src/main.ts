interface Constant {
  number: number;
  text: string;
  flag: boolean;
  note: null;
}
interface Varying {
  varyingNumber: number;
  varyingText: string;
  varyingFlag: boolean;
  varyingNote: number | null;
}

function readConstant(value: Constant): string {
  return value.number + "|" + value.text + "|" + (value.flag ? "yes" : "no") + "|" + (value.note === null ? "null" : "other");
}
function readVarying(value: Varying): string {
  return value.varyingNumber + "|" + value.varyingText + "|" + (value.varyingFlag ? "yes" : "no") + "|" + (value.varyingNote === null ? "null" : "other");
}
// expect-ir: c,llvm,jvm: no field.get in readConstant
// expect-ir: c,llvm,jvm: no tagof in readConstant
// expect-ir: c,llvm,jvm: count field.get in readVarying == 4

function makeConstant(): Constant {
  return { number: 37, text: "ready", flag: true, note: null };
}
function makeVarying(): Varying {
  return { varyingNumber: 37, varyingText: "ready", varyingFlag: true, varyingNote: null };
}

export function constants(change: boolean): string {
  const varied = makeVarying();
  const first = readVarying(varied);
  if (change) {
    varied.varyingNumber = 42;
    varied.varyingText = "later";
    varied.varyingFlag = false;
    varied.varyingNote = 7;
  }
  return readConstant(makeConstant()) + ";" + first + ";" + readVarying(varied);
}

interface Payload { parsed: number }
function readParsed(value: Payload): number {
  return value.parsed;
}
// expect-ir: c,llvm,jvm: count field.get in readParsed == 1

export function parser(): number {
  return readParsed({ parsed: 37 }) + readParsed(JSON.parse('{"parsed":42}') as Payload);
}

interface Computed { computed: number; other: number }
// expect-ir: c,llvm,jvm: count field.get in readComputed == 1
function readComputed(value: Computed): number {
  return value.computed;
}
export function computed(change: boolean): number {
  const value: Computed = { computed: 37, other: 0 };
  const key: keyof Computed = change ? "computed" : "other";
  const first = readComputed(value);
  value[key] = 42;
  return first + readComputed(value);
}

interface Assigned { assigned: number }
// expect-ir: c,llvm,jvm: count field.get in readAssigned == 1
function readAssigned(value: Assigned): number {
  return value.assigned;
}
export function assign(amount: number): number {
  const value: Assigned = { assigned: 37 };
  const first = readAssigned(value);
  const patch: Record<string, number> = { assigned: amount };
  Object.assign(value, patch);
  return first + readAssigned(value);
}

interface Spread { spread: number }
// expect-ir: c,llvm,jvm: count field.get in readSpread == 1
function readSpread(value: Spread): number {
  return value.spread;
}
export function spread(amount: number): number {
  const before: Spread = { spread: 37 };
  const addition = { spread: amount };
  const after: Spread = { ...before, ...addition };
  return readSpread(before) + readSpread(after);
}

class Early {
  item?: number;
  constructor(log: number[]) {
    log.push(this.item === undefined ? 1 : 0);
    this.item = 37;
  }
}
class Abandoned {
  partial?: number;
  constructor(all: Abandoned[], fail: boolean) {
    all.push(this);
    if (fail) throw new Error("abandoned");
    this.partial = 37;
  }
}
export function early(): number {
  const log: number[] = [];
  const value = new Early(log);
  return (value.item ?? 0) + log[0];
}
export function abandoned(fail: boolean): number {
  const all: Abandoned[] = [];
  try {
    new Abandoned(all, fail);
  } catch {
    return all[0].partial ?? -1;
  }
  return all[0].partial ?? -1;
}

class Ready {
  item: number;
  constructor() { this.item = 37; }
}
function readReady(value: Ready): number {
  return value.item;
}
// expect-ir: c,llvm,jvm: no field.get in readReady
export function initialization(): number {
  return readReady(new Ready());
}

interface Binding { bound: number | null }
function readBinding(value: Binding): number {
  const number = value.bound;
  return number === null ? 0 : number;
}

export function throughClosure(pick: boolean): number {
  let latest: Binding = { bound: null };
  var remembered: Binding = latest;
  const read = () => readBinding(remembered);
  if (pick) {
    latest = { bound: 37 };
    remembered = latest;
  }
  return read();
}

interface Hidden { hidden: number }
function makeHidden(): Hidden { return { hidden: 37 }; }
function hideHidden(pick: boolean): unknown {
  if (pick) return makeHidden();
  return "not a record";
}
function readHidden(value: Hidden): number { return value.hidden; }
// expect-ir: c,llvm,jvm: count field.get in readHidden == 1
export function unchecked(pick: boolean): number {
  const hidden = hideHidden(pick);
  if (typeof hidden !== "object" || hidden === null) return readHidden(makeHidden());
  return readHidden(hidden as Hidden);
}

interface Zero { zero: number }
function reciprocal(value: Zero): number { return 1 / value.zero; }
// expect-ir: c,llvm,jvm: count field.get in reciprocal == 1
export function signedZeros(): string {
  return String(reciprocal({ zero: 0 })) + "," + String(reciprocal({ zero: -0 }));
}

interface Rate { ratio: number }
function readRatio(value: Rate): number { return value.ratio === 1.25 ? 13 : 17; }
// expect-ir: c,llvm,jvm: no field.get in readRatio
// expect-ir: c,llvm,jvm: no eq in readRatio
export function ratio(): number { return readRatio({ ratio: 1.25 }); }

interface UniformKeys { alpha: number; beta: number }
interface VaryingKeys { first: number; second: number }

function readUniformKey(value: UniformKeys, key: string): number {
  // @ts-expect-error TS7053: the input can name a missing property.
  const selected: unknown = value[key];
  return typeof selected === "number" ? selected : -1;
}

function readVaryingKey(value: VaryingKeys, key: string): number {
  // @ts-expect-error TS7053: the input can name a missing property.
  const selected: unknown = value[key];
  return typeof selected === "number" ? selected : -1;
}

function readFixedKey(value: VaryingKeys): number {
  const key = "second";
  return value[key];
}

// expect-ir: c,llvm,jvm: no field.get in ¢has0
// expect-ir: c,llvm,jvm: count lt in ¢has0 >= 1
// expect-ir: c,llvm,jvm: count field.get in ¢has1 == 2
// expect-ir: c,llvm,jvm: no field.get in readFixedKey
export function keys(choice: number): string {
  const uniform: UniformKeys = { alpha: 1, beta: 1 };
  const varying: VaryingKeys = { first: 1, second: 2 };
  const uniformKey = choice === 0 ? "alpha" : choice === 1 ? "beta" : "missing";
  const varyingKey = choice === 0 ? "first" : choice === 1 ? "second" : "missing";
  return readUniformKey(uniform, uniformKey) + "," + readVaryingKey(varying, varyingKey) + "," + readFixedKey(varying);
}
