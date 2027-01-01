// `t.kind()` in a function whose `T extends typeof Base` names the base's
// static, whatever class the call gives. Each group has classes of its own:
// a class held at `typeof Base` anywhere else would hide the defect.

class Lamp {
  static watts = 1;
  static kind(): string {
    return "lamp";
  }
  static describe(): string {
    return this.kind() + this.watts;
  }
}
class Led extends Lamp {
  static override watts = 2;
  static override kind(): string {
    return "led";
  }
}

function bounded<T extends typeof Lamp>(lamp: T): string {
  return lamp.kind() + lamp.watts + lamp.describe();
}

export function onlyTheSubclass(n: number): string {
  return bounded(Led) + n;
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

function written<T extends typeof Pen>(pen: T): string {
  return pen.kind();
}

export function both(n: number): string {
  return written(Quill) + written(Pen) + written<typeof Quill>(Quill) + n;
}

class Cup {
  static kind(): string {
    return "cup";
  }
}
class Mug extends Cup {
  static override kind(): string {
    return "mug";
  }
}

function inner<T extends typeof Cup>(cup: T): string {
  return cup.kind();
}
function outer<T extends typeof Cup>(cup: T): string {
  return inner(cup) + inner<T>(cup);
}

export function nested(n: number): string {
  return outer(Mug) + n;
}

class Door {
  static kind(): string {
    return "door";
  }
}
class Gate extends Door {
  static override kind(): string {
    return "gate";
  }
}

function plain(door: typeof Door): string {
  return door.kind();
}

// The control: the parameter is declared at the class itself.
export function declared(n: number): string {
  return plain(Gate) + plain(Door) + n;
}
