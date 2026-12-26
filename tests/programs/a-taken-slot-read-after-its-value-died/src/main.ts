// A load that takes a slot's reference leaves the slot naming a string it no
// longer holds until the store that overwrites it (`own::taking`). While the
// taken value is still used, the string is alive and a reader of the slot sees
// what JavaScript does. Once its last use has released it, nothing may read the
// slot before the store: not a callee that reads the binding or the field, and
// not a handler a throw reaches. Each arm has a control that differs from it in
// one thing and keeps its take.
//
// (e) is the other half: a store through another value that names the same
// field gives up the string the load took.
//
// The fill each reader makes first allocates a string the size of the one
// released, so a read of the slot after the release finds the fill there.

function fill(seed: number): string {
  return "QRSTUVWX".slice(0, 3 + (seed & 3)) + String(seed & 7);
}

function grown(seed: number): string {
  return "abcdefgh".slice(0, 3 + (seed & 3)) + String(seed & 7);
}

let text = "ab";

function peekText(seed: number): string {
  const made = fill(seed);
  return made.length + ":" + text;
}

// The control's callee: the same fill, and no read of `text`.
function peekFill(seed: number): string {
  const made = fill(seed);
  return made.length + ":" + made;
}

// (a) A callee reads the binding after the taken value's last use.
export function moduleReadAfterTheLastUse(seed: number): string {
  text = grown(seed);
  const taken = text;
  const length = taken.length;
  const seen = peekText(seed);
  text = "fresh";
  return length + "|" + seen + "|" + text;
}

export function moduleReadAfterTheLastUseControl(seed: number): string {
  text = grown(seed);
  const taken = text;
  const length = taken.length;
  const seen = peekFill(seed);
  text = "fresh";
  return length + "|" + seen + "|" + text;
}

// (b) The same through a field, read by a method.
class Holder {
  out = "ab";

  peekOut(seed: number): string {
    const made = fill(seed);
    return made.length + ":" + this.out;
  }

  peekFill(seed: number): string {
    const made = fill(seed);
    return made.length + ":" + made;
  }

  readAfterTheLastUse(seed: number): string {
    this.out = grown(seed);
    const taken = this.out;
    const length = taken.length;
    const seen = this.peekOut(seed);
    this.out = "fresh";
    return length + "|" + seen + "|" + this.out;
  }

  readAfterTheLastUseControl(seed: number): string {
    this.out = grown(seed);
    const taken = this.out;
    const length = taken.length;
    const seen = this.peekFill(seed);
    this.out = "fresh";
    return length + "|" + seen + "|" + this.out;
  }
}

export function fieldReadAfterTheLastUse(seed: number): string {
  return new Holder().readAfterTheLastUse(seed);
}

export function fieldReadAfterTheLastUseControl(seed: number): string {
  return new Holder().readAfterTheLastUseControl(seed);
}

// (c) A callee throws after the taken value's last use, before the store, and
// a handler reads the binding and the field. The control's callee returns.
function check(seed: number, throws: boolean): number {
  const made = fill(seed);
  if (throws) throw new Error("stop " + made);
  return made.length;
}

function takeThenCheck(seed: number, throws: boolean): number {
  const taken = text;
  const length = taken.length;
  const checked = check(seed, throws);
  text = "fresh";
  return length + checked;
}

function moduleThrow(seed: number, throws: boolean): string {
  text = grown(seed);
  let seen = "";
  try {
    seen = "in:" + String(takeThenCheck(seed, throws));
  } catch (error) {
    seen = "caught:" + text;
  }
  try {
    const taken = text;
    const length = taken.length;
    seen += "|" + String(length + check(seed, throws));
    text = "again";
  } catch (error) {
    seen += "|caught here:" + text;
  }
  return seen + "|" + text;
}

export function moduleThrowAfterTheLastUse(seed: number): string {
  return moduleThrow(seed, true);
}

export function moduleThrowAfterTheLastUseControl(seed: number): string {
  return moduleThrow(seed, false);
}

class Checked {
  out = "ab";

  takeThenCheck(seed: number, throws: boolean): number {
    const taken = this.out;
    const length = taken.length;
    const checked = check(seed, throws);
    this.out = "fresh";
    return length + checked;
  }

  run(seed: number, throws: boolean): string {
    this.out = grown(seed);
    let seen = "";
    try {
      seen = "in:" + String(this.takeThenCheck(seed, throws));
    } catch (error) {
      seen = "caught:" + this.out;
    }
    return seen + "|" + this.out;
  }
}

export function fieldThrowAfterTheLastUse(seed: number): string {
  return new Checked().run(seed, true);
}

export function fieldThrowAfterTheLastUseControl(seed: number): string {
  return new Checked().run(seed, false);
}

// (e) A store through another value naming the same field, between the load
// and the store that would complete the take: when the two name one object,
// that store gives up the string the load took. The control's second value
// names another object.
class Box {
  s = "ab";
}

function storeThrough(a: Box, b: Box, seed: number): string {
  const made = fill(seed);
  const taken = a.s;
  b.s = made;
  const seen = taken + "/" + b.s.length;
  a.s = "fresh" + String(seed & 7);
  return seen + "|" + a.s + "|" + b.s;
}

export function fieldStoredThroughAnAlias(seed: number): string {
  const one = new Box();
  one.s = grown(seed);
  return storeThrough(one, one, seed);
}

export function fieldStoredThroughAnAliasControl(seed: number): string {
  const one = new Box();
  one.s = grown(seed);
  return storeThrough(one, new Box(), seed);
}

// (d) A callee that reads the binding while the taken value is still to be
// appended to sees the string intact, and the take stands: the append is in
// place (`tests/memory/a-module-binding-append-is-taken-across-a-reader`).
function lengthOfText(): number {
  return text.length;
}

export function moduleReadBeforeTheAppend(seed: number): string {
  text = "<" + String(seed & 7);
  for (let i = 0; i < 24; i++) text = text + "xy".charAt(lengthOfText() & 1);
  return text;
}

class Reader {
  out = "";

  lengthOfOut(): number {
    return this.out.length;
  }

  fill(seed: number): string {
    this.out = "<" + String(seed & 7);
    for (let i = 0; i < 24; i++) this.out = this.out + "xy".charAt(this.lengthOfOut() & 1);
    return this.out;
  }
}

export function fieldReadBeforeTheAppend(seed: number): string {
  return new Reader().fill(seed);
}
