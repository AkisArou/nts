// run: check
// backend: llvm
//
// The LLVM twin of a-recursion-through-an-interface-accessor-is-caught-as-node-catches-it: the same program, on LLVM.
interface Depth {
  readonly depth: number;
}
class Leaf implements Depth {
  get depth(): number {
    return 0;
  }
}
class Inner implements Depth {
  readonly n: number;
  constructor(n: number) {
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

interface Sink {
  total: number;
  v: number;
}
class Cell implements Sink {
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

