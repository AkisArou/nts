// The control for a-made-class-under-an-unmade-override-with-fewer-parameters:
// the same hierarchy, with every override declaring the parameter it
// overrides and nothing else changed, so no bridge is needed at any level.
abstract class Shape {
  abstract describe(width: number): string;

  measure(width: number): number {
    return this.describe(width).length;
  }
}

class Mid extends Shape {
  describe(width: number): string {
    return "mid";
  }
}

class Dot extends Mid {
  describe(width: number): string {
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

// Two holes deep, with every parameter declared.
abstract class One {
  abstract name(width: number): string;

  size(width: number): number {
    return this.name(width).length;
  }
}

class Two extends One {
  name(width: number): string {
    return "two";
  }
}

class Three extends Two {
  name(width: number): string {
    return "three";
  }
}

class Four extends Three {
  name(width: number): string {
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
