// A static method is compiled once per class it is called through. A
// `JSON.parse` in it is read by the type of the place it is written into, in
// every one of those copies.

interface Row {
  id: number;
  tags: string[];
}

class Store {
  static prefix = "store";
  static last: Row = { id: 0, tags: [] };
  static declared(text: string): string {
    const row: Row = JSON.parse(text);
    return this.prefix + row.id + row.tags.join("+");
  }
  static held(text: string): string {
    const rows = JSON.parse(text);
    return this.prefix + this.total(rows);
  }
  static total(rows: number[]): number {
    let sum = 0;
    for (const value of rows) sum += value;
    return sum;
  }
  static row(text: string): Row {
    this.last = JSON.parse(text);
    return this.last;
  }
}

class Shelf extends Store {
  static override prefix = "shelf";
  static override total(rows: number[]): number {
    return rows.length;
  }
}

// The numeric case pool includes NaN, which is not a JSON number.
function whole(n: number): number {
  return Number.isFinite(n) ? n | 0 : 0;
}

const row = (n: number): string => `{"id":${whole(n)},"tags":["a","b${n}"]}`;

export function declared(n: number): string {
  return Store.declared(row(n)) + " " + Shelf.declared(row(n + 1));
}

export function held(n: number): string {
  const text = `[${whole(n)},4,5]`;
  return Store.held(text) + " " + Shelf.held(text);
}

export function stored(n: number): string {
  Store.row(row(n));
  Shelf.row(row(n + 1));
  return Store.last.id + Store.last.tags.join() + " " + Shelf.last.id + Shelf.last.tags.join();
}
