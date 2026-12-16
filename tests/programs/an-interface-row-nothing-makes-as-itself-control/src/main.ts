// The control of `an-interface-row-nothing-makes-as-itself`: the method is
// called on each class directly, through no interface.
class Square {
  side: number;
  constructor(side: number) {
    this.side = side;
  }
  area(): number {
    return this.side * this.side;
  }
}

class Line {
  length: number;
  constructor(length: number) {
    this.length = length;
  }
  area(): number {
    return this.length * 0;
  }
}

console.log(new Square(3).area() + new Line(4).area());
