// An array of a subclass passes where an array of its base is wanted with no
// conversion between, so growing it by its length through the base's view
// leaves holes that the subclass's view then walks. Each function below grows
// an array of its own subclass through one kind of edge (a call, a virtual
// call, a closure, a field, a return, a module variable, an `unknown`) and
// walks it at the subclass: `forEach` and `filter` skip the holes, and the
// filled slot reads back. The compiler decides holes by element type, so each
// edge must join the subclass to its base
// (docs/foundations/objects.md#holes); a missed one leaves the subclass's
// reads unchecked and walks the sentinel as an element. Each edge has a class
// pair of its own, so that no other edge's join can stand in for it.
//
// The control, `keptThroughACall`, is `throughACall` with a length store that
// does not grow, so it has no hole.

class Root {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
  weight(): number {
    return this.n;
  }
}

function walk<T extends Root>(subs: T[]): string {
  let visits = 0;
  let weight = 0;
  subs.forEach((sub) => {
    visits++;
    weight += sub.weight();
  });
  const kept = subs.filter((sub) => sub.n > 0).length;
  return `${subs.length} ${visits} ${weight} ${kept} ${subs[0].weight()}`;
}

function grownLength(n: number): number {
  return 3 + (n & 1);
}

class CallBase extends Root {}
class CallSub extends CallBase {
  weight(): number {
    return this.n * 10;
  }
}

function grow(xs: CallBase[], n: number): void {
  xs.length = grownLength(n);
}

export function throughACall(n: number): string {
  const xs = [new CallSub(1 + (n & 3))];
  grow(xs, n);
  return walk(xs);
}

class VirtualBase extends Root {}
class VirtualSub extends VirtualBase {
  weight(): number {
    return this.n * 10;
  }
}

class Grower {
  take(xs: VirtualBase[], n: number): void {
    xs.length = grownLength(n);
  }
}

class Keeper extends Grower {
  take(xs: VirtualBase[], _n: number): void {
    xs.length = Math.min(xs.length, 1);
  }
}

function grower(n: number): Grower {
  return n >= 0 ? new Grower() : new Keeper();
}

export function throughAVirtualCall(n: number): string {
  const xs = [new VirtualSub(1 + (n & 3))];
  grower(n).take(xs, n);
  return walk(xs);
}

class ClosureBase extends Root {}
class ClosureSub extends ClosureBase {
  weight(): number {
    return this.n * 10;
  }
}

export function throughAClosure(n: number): string {
  const growers: ((xs: ClosureBase[]) => void)[] = [
    (xs) => {
      xs.length = grownLength(n);
    },
  ];
  const xs = [new ClosureSub(1 + (n & 3))];
  growers[0](xs);
  return walk(xs);
}

class FieldBase extends Root {}
class FieldSub extends FieldBase {
  weight(): number {
    return this.n * 10;
  }
}

class Holder {
  items: FieldBase[];
  constructor(items: FieldBase[]) {
    this.items = items;
  }
}

export function throughAField(n: number): string {
  const xs = [new FieldSub(1 + (n & 3))];
  const holder = new Holder(xs);
  holder.items.length = grownLength(n);
  return walk(xs);
}

class ReturnBase extends Root {}
class ReturnSub extends ReturnBase {
  weight(): number {
    return this.n * 10;
  }
}

function asBase(xs: ReturnSub[]): ReturnBase[] {
  return xs;
}

export function throughAReturn(n: number): string {
  const xs = [new ReturnSub(1 + (n & 3))];
  asBase(xs).length = grownLength(n);
  return walk(xs);
}

class ModuleBase extends Root {}
class ModuleSub extends ModuleBase {
  weight(): number {
    return this.n * 10;
  }
}

let shared: ModuleBase[] = [];

export function throughAModuleVariable(n: number): string {
  const xs = [new ModuleSub(1 + (n & 3))];
  shared = xs;
  shared.length = grownLength(n);
  return walk(xs);
}

class UnknownBase extends Root {}
class UnknownSub extends UnknownBase {
  weight(): number {
    return this.n * 10;
  }
}

export function throughUnknown(n: number): string {
  const xs = [new UnknownSub(1 + (n & 3))];
  const hidden: unknown = xs;
  (hidden as UnknownBase[]).length = grownLength(n);
  return walk(xs);
}

class KeptBase extends Root {}
class KeptSub extends KeptBase {
  weight(): number {
    return this.n * 10;
  }
}

function keep(xs: KeptBase[], n: number): void {
  xs.length = Math.min(xs.length, grownLength(n));
}

export function keptThroughACall(n: number): string {
  const xs = [new KeptSub(1 + (n & 3))];
  keep(xs, n);
  return walk(xs);
}
