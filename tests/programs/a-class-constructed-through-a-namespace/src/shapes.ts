export class Point {
  readonly x: number;
  readonly y: number;

  constructor(x: number, y: number) {
    this.x = x;
    this.y = y;
  }

  static origin(): Point {
    return new Point(0, 0);
  }
}

export class Box<T> {
  readonly item: T;

  constructor(item: T) {
    this.item = item;
  }
}
