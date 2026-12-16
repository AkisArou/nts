// A call through an interface: the interface is a face no allocation names,
// and its row holds the declarations its implementers' rows fill. It is kept
// as declared. The control calls the method on the classes directly.
interface Shape {
  area(): number;
}

class Square implements Shape {
  side: number;
  constructor(side: number) {
    this.side = side;
  }
  area(): number {
    return this.side * this.side;
  }
}

class Line implements Shape {
  length: number;
  constructor(length: number) {
    this.length = length;
  }
  area(): number {
    return this.length * 0;
  }
}

function measure(shape: Shape): number {
  return shape.area();
}

const shapes: Shape[] = [new Square(3), new Line(4)];
let total = 0;
for (const shape of shapes) total += measure(shape);
console.log(total);
