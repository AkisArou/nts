// A field declared `t!: T` that the program is seen to write before anything
// can read it is an ordinary one, read without a test; any other is
// `undefined` until it is written (`hir/lower/unset_fields.rs`).
//
// Each class here writes its `value` in one way. The unit test in that module
// asks which of them are proved. This program asks that every answer is
// node's, and that is what a wrong proof would change: the `Un` classes read
// ahead of the write.

interface Cell {
  n: number;
}

function caught(run: () => number | string): string {
  try {
    return String(run());
  } catch (error) {
    return error instanceof Error ? error.message : "another error";
  }
}

// Proved.

/** By the constructor, on both branches. */
class InConstructor {
  value!: Cell;
  constructor(n: number) {
    if (n > 2) this.value = { n };
    else this.value = { n: -n };
  }
}

/** By a method the constructor calls. */
class ByItsMethod {
  value!: Cell;
  constructor(n: number) {
    this.setup(n);
  }
  setup(n: number): void {
    this.value = { n };
  }
}

/** By the statement after each `new`. */
class ByItsMaker {
  value!: Cell;
  label = "made";
}

/** By its maker, whose name for it says another type. */
class ByAnotherName {
  value!: Cell;
}

/** By a method the maker calls. */
class ByInit {
  value!: Cell;
  init(n: number): void {
    if (n < 0) throw new Error("negative");
    this.value = { n };
  }
}

/** By a method every class below writes it in. */
class Shape {
  value!: Cell;
  init(n: number): void {
    this.value = { n };
  }
}
class Square extends Shape {
  override init(n: number): void {
    this.value = { n: n * n };
  }
}

/** A function stored in the object, which nothing calls before the write. */
class KeepsAReader {
  value!: Cell;
  read = (): number => this.value.n;
  constructor(n: number) {
    this.value = { n };
  }
}

/** Below a library class that runs nothing of the program's. */
class InAnError extends Error {
  value!: Cell;
  constructor(n: number) {
    super("made");
    this.value = { n };
  }
}

export function proved(n: number): string {
  const made = new ByItsMaker();
  made.value = { n };
  const other: { value: Cell } = new ByAnotherName();
  other.value = { n };
  const inited = new ByInit();
  inited.init(n < 0 ? -n : n);
  const square = new Square();
  square.init(n);
  const shape = new Shape();
  shape.init(n);
  let sum = 0;
  for (let i = 0; i < 4; i++) {
    const each = new ByInit();
    if (i === 2) continue;
    each.init(i);
    sum += each.value.n;
  }
  return [
    new InConstructor(n).value.n,
    new ByItsMethod(n).value.n,
    made.value.n,
    other.value.n,
    inited.value.n,
    square.value.n,
    shape.value.n,
    new KeepsAReader(n).read(),
    new InAnError(n).value.n,
    sum,
  ].join();
}

// Not proved: a path that raises.

class UnThrows {
  value!: Cell;
  init(n: number, bad: boolean): void {
    if (bad) throw new Error("bad");
    this.value = { n };
  }
}

export function raises(n: number): string {
  const h = new UnThrows();
  const first = caught(() => {
    h.init(n, n > 2);
    return "ran";
  });
  return `${first} ${caught(() => h.value.n)}`;
}

class UnLeaves {
  value!: Cell;
}

let left: (() => number) | null = null;

function leave(n: number): number {
  const read = (): number => h.value.n;
  left = read;
  const h = new UnLeaves();
  if (n > 2) throw new Error("left");
  h.value = { n };
  return read();
}

export function leaves(n: number): string {
  const first = caught(() => leave(n));
  return `${first} ${caught(() => (left === null ? "none" : left()))}`;
}

// A method that reads it, or hands the object on, before the write.

class UnReadsFirst {
  value!: Cell;
  found = "";
  init(n: number): void {
    this.found = String(this.value === undefined);
    this.value = { n };
  }
}

const seen: string[] = [];

function note(h: UnHandsOut | UnHandedByConstructor): void {
  seen.push(caught(() => h.value.n));
}

class UnHandsOut {
  value!: Cell;
  init(n: number): void {
    note(this);
    this.value = { n };
  }
}

class UnHandedByConstructor {
  value!: Cell;
  constructor(n: number) {
    note(this);
    this.value = { n };
  }
}

class UnCallsItsReader {
  value!: Cell;
  found = "";
  read: () => number;
  constructor(n: number) {
    this.read = () => this.value.n;
    const read = this.read;
    this.found = caught(() => read());
    this.value = { n };
  }
}

export function handedOut(n: number): string {
  seen.length = 0;
  const first = new UnReadsFirst();
  first.init(n);
  const out = new UnHandsOut();
  out.init(n);
  const constructed = new UnHandedByConstructor(n);
  const reader = new UnCallsItsReader(n);
  return `${first.found} ${seen.join()} ${reader.found} ${first.value.n + out.value.n + constructed.value.n + reader.value.n}`;
}

// A base constructor that calls a method the class overrides.

class Base {
  log = "";
  constructor() {
    this.setup();
  }
  setup(): void {
    this.log = "base";
  }
}

class UnOverrides extends Base {
  value!: Cell;
  override setup(): void {
    this.log = caught(() => this.value.n);
  }
}

export function overridden(n: number): string {
  const h = new UnOverrides();
  h.value = { n };
  return `${h.log} ${h.value.n}`;
}

// A generator's body runs only when asked, and an async one's rest later.

class UnGenerates {
  value!: Cell;
  *init(n: number): Generator<number> {
    this.value = { n };
    yield n;
  }
}

class UnAwaits {
  value!: Cell;
  async init(n: number): Promise<void> {
    await null;
    this.value = { n };
  }
}

export function later(n: number): string {
  const h = new UnGenerates();
  const steps = h.init(n);
  const before = caught(() => h.value.n);
  steps.next();
  const a = new UnAwaits();
  void a.init(n);
  return `${before} ${h.value.n} ${caught(() => a.value.n)}`;
}

// A call that need not write it: conditional, returning early, or a method
// one class overrides.

class UnConditional {
  value!: Cell;
  init(n: number): void {
    this.value = { n };
  }
}

class UnReturns {
  value!: Cell;
  init(n: number): void {
    if (n > 2) return;
    this.value = { n };
  }
}

class UnVirtual {
  value!: Cell;
  init(n: number): void {
    this.value = { n };
  }
}
class Skips extends UnVirtual {
  override init(n: number): void {
    void n;
  }
}

export function conditional(n: number): string {
  const h = new UnConditional();
  if (n > 2) h.init(n);
  const r = new UnReturns();
  r.init(n);
  const v = new UnVirtual();
  v.init(n);
  const s = new Skips();
  s.init(n);
  return [h, r, v, s].map((each) => caught(() => each.value.n)).join();
}

// Made somewhere that does not write it.

class UnReturned {
  value!: Cell;
}
class UnListed {
  value!: Cell;
}
class UnPassed {
  value!: Cell;
}

function make(): UnReturned {
  return new UnReturned();
}

function look(h: UnPassed): string {
  return caught(() => h.value.n);
}

export function elsewhere(n: number): string {
  const a = new UnReturned();
  a.value = { n };
  const b = new UnListed();
  b.value = { n };
  const all = [new UnListed(), b];
  const c = new UnPassed();
  c.value = { n };
  const text = all.map((each) => caught(() => each.value.n)).join();
  return `${a.value.n} ${caught(() => make().value.n)} ${text} ${look(c)} ${look(new UnPassed())}`;
}

/** Read by a class made before the write. */
class UnSeenByAnother {
  value!: Cell;
}

export function seenByAnother(n: number): string {
  class Reader {
    found = caught(() => h.value.n);
  }
  const h = new UnSeenByAnother();
  const reader = new Reader();
  h.value = { n };
  return `${reader.found} ${h.value.n}`;
}

/** A private name spelled as the base's, which is another field. */
class UnPrivate {
  #value!: Cell;
  put(n: number): void {
    this.#value = { n };
  }
  get(): number {
    return this.#value.n;
  }
}
class OwnPrivate extends UnPrivate {
  #value: Cell;
  constructor(n: number) {
    super();
    this.#value = { n };
  }
  own(): number {
    return this.#value.n;
  }
}

export function privately(n: number): string {
  const h = new OwnPrivate(n);
  const before = caught(() => h.get());
  h.put(n + 1);
  return `${before} ${h.own()} ${h.get()}`;
}

/** Declared again by a subclass, whose slot is the base's. */
class UnRestated {
  value!: Cell;
}
class Restates extends UnRestated {
  override value: Cell = { n: 9 };
}

export function restated(n: number): string {
  const h = new UnRestated();
  const before = caught(() => h.value.n);
  h.value = { n };
  const other: UnRestated = new Restates();
  return `${before} ${h.value.n} ${other.value.n} ${new Restates().value.n}`;
}

// Reads a test already answered (`compiler/core/tests/present_entries.rs`
// counts the tests each keeps).

class Tested {
  value!: Cell;
}

function fresh(): Tested {
  return new Tested();
}

function throughAWrite(h: Tested): number {
  h.value = { n: 3 };
  return h.value.n;
}

function throughATest(h: Tested): number {
  if (h.value === undefined) return -1;
  return h.value.n + h.value.n;
}

function throughACall(h: Tested): number {
  h.value = { n: 4 };
  seen.push("call");
  return h.value.n;
}

function throughNothing(h: Tested): number {
  return h.value.n;
}

export function tested(n: number): string {
  const h = fresh();
  const text = `${throughATest(h)} ${caught(() => throughNothing(h))}`;
  const more = n > 2 ? throughAWrite(h) : throughACall(h);
  return `${text} ${more} ${throughATest(h)} ${throughNothing(h)}`;
}
