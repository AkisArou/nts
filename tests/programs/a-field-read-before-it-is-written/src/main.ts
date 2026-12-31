// `cell!: Cell` tells the checker that something writes the field before it is
// read, and nothing does until the program does it.
//
// Before, a read ahead of that write took the type's word: `=== undefined`
// folded to false, a number read 0, and a member read followed a null pointer:
// SIGSEGV on C and LLVM, a NullPointerException on the JVM. A field the program
// is not seen to write first is `undefined` until then
// (`hir/lower/unset_fields.rs`).
//
// The control writes each field before the first read. Which fields the program
// is seen to write first is a-field-written-before-it-is-shown.

interface Cell {
  n: number;
}

class Counter {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
  next(): number {
    this.n += 1;
    return this.n;
  }
}

class Holder {
  cell!: Cell;
  name!: string;
  count!: number;
  list!: number[];
  ready!: boolean;
  big!: bigint;
  either!: Cell | null;
  counter!: Counter;
  step!: (n: number) => number;
  #hidden!: Cell;

  fill(seed: number): void {
    this.cell = { n: seed };
    this.name = `s${seed}`;
    this.count = seed;
    this.list = [seed, seed + 1];
    this.ready = seed > 2;
    this.big = 7n;
    this.either = null;
    this.counter = new Counter(seed);
    this.step = (n) => n + seed;
    this.#hidden = { n: seed * 3 };
  }
  own(): number {
    return this.cell.n;
  }
  hidden(): number {
    return this.#hidden.n;
  }
}

function caught(run: () => string): string {
  try {
    return run();
  } catch (error) {
    return error instanceof TypeError ? error.message : "another error";
  }
}

/** `run` of a holder nothing has filled, then of the same one filled. */
function twice(seed: number, run: (holder: Holder) => string): string {
  const holder = new Holder();
  const before = run(holder);
  holder.fill(seed);
  return `${before} | ${run(holder)}`;
}

/** `===`, `!==` and `== null`. */
export function compared(seed: number): string {
  return twice(seed, (h) =>
    [
      h.cell === undefined,
      h.name === undefined,
      h.count === undefined,
      h.list !== undefined,
      h.ready === undefined,
      h.big === undefined,
      h.either === undefined,
      h.either === null,
      h.either == null,
      h.count == null,
      h.count === seed,
      h.name === `s${seed}`,
    ].join(),
  );
}

/** Truthiness, `typeof`, `??`, `||`, `?.`, and the value where any will do. */
export function asked(seed: number): string {
  const made: Cell = { n: -1 };
  return twice(seed, (h) =>
    [
      `${h.cell ? 1 : 0}${!h.cell}${!h.name}${h.count ? 1 : 0}`,
      `${typeof h.cell} ${typeof h.name} ${typeof h.count} ${typeof h.list} ${typeof h.ready} ${typeof h.big}`,
      `${(h.cell ?? made).n} ${(h.cell || made).n} ${h.count ?? -2} ${h.cell?.n} ${h.list?.length}`,
      `${h.name} ${h.count} ${h.ready} ${h.big} ${String(h.either)}`,
    ].join(" / "),
  );
}

/** `undefined` is NaN as a number. */
export function counted(seed: number): string {
  return twice(seed, (h) => {
    const sum = h.count + 1;
    const over = h.count > 1;
    return `${sum} ${over} ${h.count * 2} ${-h.count}`;
  });
}

/** Reading a member of nothing, writing one, calling one and walking it. */
export function thrown(seed: number): string {
  return twice(seed, (h) =>
    [
      caught(() => String(h.cell.n)),
      caught(() => String(h.name.length)),
      caught(() => String(h.list.length)),
      caught(() => String(h.list[0])),
      caught(() => String((h.cell.n = 4))),
      caught(() => String((h.cell.n += 4))),
      caught(() => String(h.counter.next())),
      caught(() => String(h.step(1))),
      caught(() => String(h.own())),
      caught(() => String(h.hidden())),
      caught(() => {
        const cell = h.cell;
        return String(cell.n);
      }),
    ].join("; "),
  );
}

/** A name, a pattern, an argument and an answer that hold the read. */
export function held(seed: number): string {
  const absent = (cell: Cell): boolean => cell === undefined;
  const answer = (h: Holder): Cell => h.cell;
  return twice(seed, (h) => {
    const cell = h.cell;
    const count = h.count;
    const { name, list: items, ready } = h;
    const text = `${cell === undefined} ${count === undefined} ${name === undefined} ${items === undefined}`;
    return `${text} ${ready === undefined} ${absent(h.cell)} ${answer(h) === undefined} ${caught(() => String(items.length))}`;
  });
}

/** Writing the field where it is not there yet. */
export function lazily(seed: number): string {
  const h = new Holder();
  const get = (): Cell => {
    if (!h.cell) h.cell = { n: seed };
    return h.cell;
  };
  h.count ??= seed;
  h.count += 2;
  h.count++;
  h.list ??= [];
  h.list.push(seed);
  h.name ||= "none";
  const sums = new Holder();
  sums.count += seed;
  return `${get().n} ${get().n} ${h.count} ${h.list.join()} ${h.name} ${sums.count}`;
}

interface Viewed {
  count: number;
  cell: Cell;
}

class Unset implements Viewed {
  pad = 1;
  count!: number;
  cell!: Cell;
}

class Filled implements Viewed {
  cell: Cell = { n: 5 };
  count = 6;
}

function look(view: Viewed): string {
  const text = `${view.count === undefined} ${view.count + 1} ${view.cell === undefined}`;
  return `${text} ${caught(() => String(view.cell.n))}`;
}

class Kept {
  name = "kept";
  count = 4;
  cell: Cell = { n: 6 };
}

function pick(one: Unset | Kept): string {
  return `${one.count === undefined} ${one.count + 1} ${caught(() => String(one.cell.n))}`;
}

/** Off either of two classes, one of which always has the field. */
export function either(seed: number): string {
  const unset = new Unset();
  const before = pick(unset);
  unset.count = seed;
  unset.cell = { n: seed };
  return `${before} | ${pick(unset)} | ${pick(new Kept())}`;
}

class Prefix {
  count!: number;
  pad = 17;
}

/** Through an assertion, at the class's own layout. */
export function asserted(seed: number): string {
  const made = new Prefix();
  const stored: unknown = made;
  const view = stored as { count: number };
  const before = view.count === undefined;
  made.count = seed;
  return `${before} ${view.count === undefined}`;
}

function put(view: Viewed, seed: number): void {
  view.count = seed;
  view.cell = { n: seed };
  view.count += 1;
}

/** Through an interface, read and written. */
export function viewed(seed: number): string {
  const unset = new Unset();
  const before = look(unset);
  put(unset, seed);
  return `${before} | ${look(unset)} | ${look(new Filled())}`;
}

class Box<T> {
  value!: T;
  set(value: T): void {
    this.value = value;
  }
}

/** A field of the class's own type parameter. */
export function boxed(seed: number): string {
  const numbers = new Box<number>();
  const names = new Box<string>();
  const cells = new Box<Cell>();
  const run = (): string =>
    `${numbers.value === undefined} ${numbers.value + 1} ${caught(() => String(names.value.length))} ${caught(() => String(cells.value.n))}`;
  const before = run();
  numbers.set(seed);
  names.set(`n${seed}`);
  cells.set({ n: seed });
  return `${before} | ${run()}`;
}

class Based {
  count!: number;
  cell!: Counter;
}

class Step extends Counter {
  by = 2;
}

class Derived extends Based {
  declare cell: Step;
}

/** A field a subclass declares again, at a type of its own. */
export function restated(seed: number): string {
  const h = new Derived();
  const run = (): string =>
    `${h.count === undefined} ${h.cell === undefined} ${caught(() => String(h.cell.n))}`;
  const before = run();
  h.count = seed;
  h.cell = new Step(seed);
  return `${before} | ${run()}`;
}

class Plain {
  n!: number;
  s!: string;
  pad = 1;
}

/** `JSON.stringify` leaves it out, and it is a key of the object. */
export function written(seed: number): string {
  const h = new Plain();
  const before = `${JSON.stringify(h)} ${Object.keys(h).join()} ${"n" in h}`;
  h.n = seed;
  h.s = "q";
  return `${before} | ${JSON.stringify(h)}`;
}
