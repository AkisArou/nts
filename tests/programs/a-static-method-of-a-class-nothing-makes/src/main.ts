// A static method of a class nothing makes. A static method is a function
// called by name, not through a dispatch row, so a class with no instance
// still keeps the static methods something calls. The instance method beside
// it has no instance to run on.

class Units {
  static metres(n: number): number {
    return n * 1000;
  }

  static half(n: number): number {
    return Units.metres(n) / 2;
  }

  label(n: number): number {
    return n;
  }
}

export function staticOfAnUnmadeClass(n: number): number {
  return Units.half(n) + 1;
}
