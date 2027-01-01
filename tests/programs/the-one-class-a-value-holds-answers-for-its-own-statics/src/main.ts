// A slot declared `typeof Base` that only ever holds one subclass: nothing is
// left to compare at run time, and the static reached is still the subclass's,
// not the one the declared type names. Each group has classes of its own, so
// that no other group's value widens what its slot may hold.

class Lamp {
  static watts = 1;
  static kind(): string {
    return "lamp";
  }
  static get rated(): string {
    return "lamp" + this.watts;
  }
}
class Led extends Lamp {
  static override watts = 2;
  static override kind(): string {
    return "led";
  }
  static override get rated(): string {
    return "led" + this.watts;
  }
}

function inRecord(from: { Led: typeof Lamp }): string {
  return from.Led.kind() + from.Led.rated + from.Led.watts;
}

export function record(n: number): string {
  return inRecord({ Led }) + n;
}

class Pen {
  static kind(): string {
    return "pen";
  }
}
class Quill extends Pen {
  static override kind(): string {
    return "quill";
  }
}

function same<T>(value: T): T {
  return value;
}

export function local(n: number): string {
  const pen: typeof Pen = same(Quill);
  return pen.kind() + n;
}

class Cup {
  static size = 1;
  static kind(): string {
    return "cup" + this.size;
  }
}
class Mug extends Cup {
  static override size = 2;
}
class Shelf<T extends typeof Cup> {
  constructor(readonly on: T) {}
  kind(): string {
    return this.on.kind() + this.on.size;
  }
}

export function typeArgument(n: number): string {
  return new Shelf(Mug).kind() + n;
}

class Door {
  static opened = 0;
  static kind(): string {
    return "door";
  }
}
class Gate extends Door {
  static override opened = 0;
  static override kind(): string {
    return "gate";
  }
}
let asked = 0;
function ask(door: typeof Door): typeof Door {
  asked++;
  return door;
}

// The receiver of each site runs once, before the site's arguments.
export function evaluatedOnce(n: number): string {
  asked = 0;
  Gate.opened = 0;
  ask(Gate).opened = n;
  ask(Gate).opened += 2;
  const before = ask(Gate).opened++;
  return [ask(Gate).kind(), before, Gate.opened, Door.opened, asked].join();
}

class Key {
  static kind(): string {
    return "key";
  }
}
class Card extends Key {
  static override kind(): string {
    return "card";
  }
}

function inEither(from: { key: typeof Key }): string {
  return from.key.kind();
}

// The control: the slot holds both, so the two are compared.
export function either(n: number): string {
  return inEither({ key: Key }) + inEither({ key: Card }) + n;
}
