// A made class under an override nothing makes, both declaring fewer
// parameters than the abstract method they override, called through the root.
// Only `Dot` is made, so `Mid#describe` is code no call can enter and the
// last prune removes it; `Mid` keeps its class on the JVM all the same, with
// nothing at the slot. The bridge from the root's descriptor then has to be
// `Dot`'s own: the method it overrides is the nearest ancestor that still
// declares the slot, `Shape`, not its immediate base.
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
    return "dot!";
  }
}

export function measured(width: number): number {
  let total = 0;
  for (const shape of [new Dot()] as Shape[]) {
    total = total * 10 + shape.measure(width);
  }
  return total;
}

// Two holes deep: neither `Two` nor `Three` is made, and both declare fewer
// parameters than `One`, so `Four`'s bridge is to the root three classes up.
abstract class One {
  abstract name(width: number): string;

  size(width: number): number {
    return this.name(width).length;
  }
}

class Two extends One {
  name(): string {
    return "two";
  }
}

class Three extends Two {
  name(): string {
    return "three";
  }
}

class Four extends Three {
  name(): string {
    return "four!!";
  }
}

export function sized(width: number): number {
  let total = 0;
  for (const one of [new Four(), new Four()] as One[]) {
    total = total * 10 + one.size(width);
  }
  return total;
}
