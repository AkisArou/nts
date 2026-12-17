abstract class Constraint {
  abstract chooseMethod(mark: number): "forward" | "backward" | null;

  satisfy(mark: number): number {
    const chosen = this.chooseMethod(mark);
    return chosen === null ? 1 : chosen === "forward" ? 2 : 3;
  }
}

class Unary extends Constraint {
  satisfied = false;

  chooseMethod(mark: number) {
    this.satisfied = mark > 2;
    return null;
  }
}

// The return annotation is the only difference from Unary.chooseMethod.
class AnnotatedUnary extends Constraint {
  satisfied = false;

  chooseMethod(mark: number): "forward" | "backward" | null {
    this.satisfied = mark > 2;
    return null;
  }
}

class Binary extends Constraint {
  chooseMethod(mark: number) {
    return mark > 4 ? "forward" : mark > 1 ? "backward" : null;
  }
}

class Forward extends Constraint {
  chooseMethod(_mark: number): "forward" {
    return "forward";
  }
}

function satisfyBoth(first: Constraint, mark: number): number {
  const all: Constraint[] = [first, new Binary()];
  let total = 0;
  for (const constraint of all) total = total * 4 + constraint.satisfy(mark);
  return total;
}

export function inferred(mark: number): number {
  return satisfyBoth(new Unary(), mark);
}

export function annotated(mark: number): number {
  return satisfyBoth(new AnnotatedUnary(), mark);
}

export function literal(mark: number): number {
  return satisfyBoth(new Forward(), mark);
}

let calls = 0;

function touch(mark: number) {
  calls += mark;
  return null;
}

export function free(mark: number): number {
  return touch(mark) === null ? calls : -1;
}

// Overrides that drop the root's parameter, called through the middle class:
// the call keeps the middle class's arguments and reads the slot's result.
// `tell` tells null from undefined, which a read of the wrong
// representation confuses.
abstract class Picker {
  abstract pick(mark: number): string | null;

  read(mark: number): number {
    const picked = this.pick(mark);
    return picked === null ? 1 : picked.length + 1;
  }
}

class NoPick extends Picker {
  picks = 0;

  pick() {
    this.picks++;
    return null;
  }
}

class NeverPick extends NoPick {
  pick() {
    this.picks += 2;
    return null;
  }
}

class TextPick extends Picker {
  pick(mark: number): string | null {
    return mark > 3 ? "text" : null;
  }
}

function tell(value: unknown): number {
  return value === null ? 1 : value === undefined ? 2 : typeof value === "string" ? 3 : 4;
}

export function fewerParameters(mark: number): number {
  let total = 0;
  for (const picker of [new NoPick(), new NeverPick(), new TextPick()] as Picker[]) {
    total = total * 5 + picker.read(mark);
  }
  for (const noPick of [new NoPick(), new NeverPick()]) {
    total = total * 50 + tell(noPick.pick()) * 10 + noPick.picks;
  }
  return total;
}

// The same through an `unknown` root, whose slot answers erased.
abstract class Source {
  abstract next(mark: number): unknown;

  read(mark: number): number {
    return this.next(mark) === undefined ? 1 : 2;
  }
}

class Counted extends Source {
  count = 0;

  next(): string | undefined {
    this.count++;
    return this.count > 1 ? "ab" : undefined;
  }
}

class Doubled extends Counted {
  next(): string | undefined {
    this.count += 2;
    return this.count > 1 ? "abc" : undefined;
  }
}

function drain(counted: Counted): number {
  const next = counted.next();
  return next === undefined ? counted.count : next.length * 10;
}

export function fewerErased(mark: number): number {
  let total = 0;
  for (const source of [new Counted(), new Doubled()] as Source[]) {
    total = total * 5 + source.read(mark);
  }
  for (const counted of [new Counted(), new Doubled()]) total = total * 50 + drain(counted);
  return total + mark;
}
