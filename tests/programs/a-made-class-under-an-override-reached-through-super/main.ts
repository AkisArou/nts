// The control for a-made-class-under-an-unmade-override-with-fewer-parameters
// that keeps the intermediate's body: `Dot` calls `super.describe()`, so
// `Mid#describe` is reached directly though nothing makes a `Mid`, and `Mid`
// declares the slot again. Its bridge from the root's descriptor is then the
// one `Dot` inherits, as it was before reachability pruned unmade rows.
abstract class Shape {
  abstract describe(width: number): string;

  measure(width: number): number {
    return this.describe(width).length;
  }
}

class Mid extends Shape {
  describe(): string {
    return "mid";
  }
}

class Dot extends Mid {
  describe(): string {
    return super.describe() + "-dot";
  }
}

export function measured(width: number): number {
  let total = 0;
  for (const shape of [new Dot()] as Shape[]) {
    total = total * 10 + shape.measure(width);
  }
  return total;
}
