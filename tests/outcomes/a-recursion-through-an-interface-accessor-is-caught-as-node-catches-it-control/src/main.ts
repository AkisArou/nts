// run: check
//
// The control of a-recursion-through-an-interface-accessor-is-caught-as-node-catches-it: the same accessors reached through abstract
// classes instead of interfaces, so the dispatch needs no interface entry, and
// C agrees with node.
abstract class Depth {
  abstract get depth(): number;
}
class Leaf extends Depth {
  get depth(): number {
    return 0;
  }
}
class Inner extends Depth {
  readonly n: number;
  constructor(n: number) {
    super();
    this.n = n;
  }
  get depth(): number {
    const next: Depth = this.n <= 0 ? new Leaf() : new Inner(this.n - 1);
    return next.depth + 1;
  }
}
const root: Depth = new Inner(1e7);
try {
  console.log(root.depth);
} catch (e) {
  console.log(String(e));
}

abstract class Sink {
  abstract total: number;
  abstract get v(): number;
  abstract set v(n: number);
}
class Cell extends Sink {
  total = 0;
  get v(): number {
    return this.total;
  }
  set v(n: number) {
    if (n > 0) {
      const next: Sink = new Cell();
      next.v = n - 1;
      this.total = next.total + 1;
    }
  }
}
const sink: Sink = new Cell();
try {
  sink.v = 1e7;
  console.log(sink.total);
} catch (e) {
  console.log(String(e));
}
console.log("after");

