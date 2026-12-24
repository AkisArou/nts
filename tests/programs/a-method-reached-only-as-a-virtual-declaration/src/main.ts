function baseAnswer(n: number): number {
  return n % 17 + 100;
}

class Shape {
  area(n: number): number {
    return baseAnswer(n);
  }
}

class Square extends Shape {
  override area(n: number): number {
    return n + 10;
  }
}

class Circle extends Shape {
  override area(n: number): number {
    return n - 10;
  }
}

function pick(n: number): Shape {
  if (n === 0) return new Circle();
  return n > 0 ? new Square() : new Circle();
}

export function area(n: number): number {
  return pick(n).area(n);
}
