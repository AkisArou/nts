// A `void` method overridden by methods that return something. A call
// through the base discards the result; a call through an override reads it,
// so the slot carries what the overrides answer, and the base's own body
// answers nothing there that anyone reads.

class Hook {
  last = 0;

  hook(mark: number): void {
    this.last = mark;
  }

  run(mark: number): number {
    this.hook(mark);
    return this.last;
  }
}

class Labelled extends Hook {
  hook(mark: number): string | number {
    this.last = mark + 1;
    return mark > 2 ? "long" : mark;
  }
}

class Relabelled extends Labelled {
  hook(mark: number): string | number {
    this.last = mark + 2;
    return mark > 5 ? "longer" : mark;
  }
}

function label(labelled: Labelled, mark: number): number {
  const value = labelled.hook(mark);
  return typeof value === "string" ? value.length : value;
}

export function used(mark: number): number {
  let total = 0;
  for (const hook of [new Hook(), new Labelled(), new Relabelled()] as Hook[]) {
    total = total * 3 + hook.run(mark);
  }
  for (const labelled of [new Labelled(), new Relabelled()]) {
    total = total * 3 + label(labelled, mark);
  }
  return total;
}

class Maybe extends Hook {
  hook(mark: number): number | undefined {
    this.last = mark + 1;
    return mark > 2 ? mark : undefined;
  }
}

class Maybe2 extends Maybe {
  hook(mark: number): number | undefined {
    this.last = mark + 2;
    return mark > 5 ? mark : undefined;
  }
}

export function optional(mark: number): number {
  let total = 0;
  for (const hook of [new Hook(), new Maybe(), new Maybe2()] as Hook[]) {
    total = total * 3 + hook.run(mark);
  }
  for (const maybe of [new Maybe(), new Maybe2()]) {
    const value = maybe.hook(mark);
    total = total * 3 + (value === undefined ? -1 : value);
  }
  return total;
}

// Siblings answering three representations, called only through the base:
// each body's result is discarded, an owned string included.
abstract class Step {
  last = 0;

  abstract step(mark: number): void;

  run(mark: number): number {
    this.step(mark);
    return this.last;
  }
}

class Either extends Step {
  step(mark: number): string | number {
    this.last = mark + 1;
    return mark > 2 ? "long" : mark;
  }
}

class Count extends Step {
  step(mark: number): number {
    this.last = mark + 2;
    return mark;
  }
}

class Text extends Step {
  step(mark: number): string {
    this.last = mark + 3;
    return "x" + mark;
  }
}

export function mixed(mark: number): number {
  let total = 0;
  for (const step of [new Either(), new Count(), new Text()] as Step[]) {
    total = total * 3 + step.run(mark);
  }
  return total;
}
