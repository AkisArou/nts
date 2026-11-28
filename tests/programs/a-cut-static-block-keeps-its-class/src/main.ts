class Picker<V> {
  constructor(readonly stored: V) {}
  pick<T>(n: number, throws: boolean): number {
    if (throws) throw 22;
    return n;
  }
}

function present(n: number): number {
  return new Picker(n).pick<number>(n, n > 20);
}

const flags: number[] = [];
let ready = 0;

export class Subject {
  static count = flags.length + 1;
  static {
    try { if (flags.length > 0) throw 1; }
    catch {
      try { ready = present(1); }
      catch { ready = 98; }
    }
  }

  constructor(readonly base: number) {}
  value(n: number): number { return n * 2 + this.base; }
}

// Moving the call out of the inner try leaves it under the same outer catch.
export class Control {
  static count = flags.length + 1;
  static {
    try { if (flags.length > 0) throw 1; }
    catch { ready = present(1); }
  }

  constructor(readonly base: number) {}
  value(n: number): number { return n * 2 + this.base; }
}

console.log("loaded");

function readCount(): number { return Subject.count; }

export function probe(n: number): number { return new Subject(1).value(n); }
export function control(n: number): number { return new Control(1).value(n); }
