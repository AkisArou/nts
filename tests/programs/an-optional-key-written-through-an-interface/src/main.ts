// Whether an optional property is there is one bit of the object holding it.
// Written through an interface, the object is any class that fits it, so the
// JVM has no one class whose field that bit is.

interface Named {
  a?: number;
}

interface Both {
  b?: string;
  a?: number;
}

class Held implements Named {
  b?: string;
  a?: number;
  constructor(n: number) {
    if (n > 5) this.a = n;
  }
}

function give(x: Named, n: number): void {
  if (n > 0) x.a = n;
}

function take(x: Named): void {
  delete x.a;
}

function has(x: Named): boolean {
  return "a" in x;
}

export function literal(n: number): string {
  const held: Both = {};
  const before = `${has(held)} ${"b" in held}`;
  give(held, n);
  const given = `${has(held)} ${"b" in held} ${Object.keys(held).join()}`;
  take(held);
  return `${before} ${given} ${has(held)} ${Object.keys(held).length}`;
}

export function instance(n: number): string {
  const held = new Held(n);
  give(held, n);
  const given = `${has(held)} ${"b" in held} ${held.a}`;
  take(held);
  return `${given} ${has(held)} ${held.a}`;
}

/** Control: the interface's own literal, which is one class. */
export function own(n: number): string {
  const held: Named = {};
  give(held, n);
  const given = has(held);
  take(held);
  return `${given} ${has(held)}`;
}

// A `boolean` that answers for an optional one has no null for its absence.
interface Step {
  done?: boolean;
  value: number;
}

class Counting {
  private readonly at: number;
  constructor(at: number) {
    this.at = at;
  }
  get done(): boolean {
    return this.at > 3;
  }
  get value(): number {
    return this.at * 2;
  }
}

function told(step: Step): string {
  return `${step.done} ${step.value} ${step.done === undefined}`;
}

export function supplied(n: number): string {
  return `${told(new Counting(n))} ${told({ value: n })} ${told({ done: true, value: n })}`;
}
