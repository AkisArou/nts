// run: check
//
// A receiver typed as a union of classes ran the first one's static, whichever
// class it held. The control, `declared`, holds the same two classes at the
// base's type. An outcome because the JVM declines storing the constructors in
// a slot of the union's layout (NTS4001, #867).

class Bolt {
  static length = 1;
  static kind(): string {
    return "bolt";
  }
  static get label(): string {
    return "bolt" + this.width;
  }
  static width = 3;
}
class Screw extends Bolt {
  static override width = 4;
  static override kind(): string {
    return "screw";
  }
  static override get label(): string {
    return "screw" + this.width;
  }
}

export function related(n: number): string {
  const part: typeof Bolt | typeof Screw = n > 0 ? Screw : Bolt;
  return part.kind() + part.label + part.width;
}

export function declared(n: number): string {
  const part: typeof Bolt = n > 0 ? Screw : Bolt;
  return part.kind() + part.label + part.width;
}

class Nail {
  static weight = 1;
  static code(): number {
    return 7;
  }
  static make(): Nail {
    return new Nail();
  }
  name(): string {
    return "nail";
  }
}
class Rivet {
  static weight = 2;
  static code(): string {
    return "r";
  }
  static make(): Rivet {
    return new Rivet();
  }
  name(): string {
    return "rivet";
  }
}
type Fastener = typeof Nail | typeof Rivet;

function choose(n: number): Fastener {
  return n > 0 ? Nail : Rivet;
}

// The two results are a number and a string.
export function unrelated(n: number): string {
  return `${choose(n).code()}${choose(n).weight}${choose(n).make().name()}`;
}

export function written(n: number): string {
  const fastener = choose(n);
  const was = fastener.weight;
  fastener.weight = n;
  fastener.weight += 1;
  const after = Nail.weight + "," + Rivet.weight;
  fastener.weight = was;
  return after;
}

function bounded<T extends Fastener>(fastener: T): string {
  return "" + fastener.code();
}

export function generic(n: number): string {
  return bounded(choose(n)) + bounded(Nail) + bounded(Rivet);
}
