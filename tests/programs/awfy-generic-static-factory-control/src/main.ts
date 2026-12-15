class Vector<E> {
  declare storage: E[] | null;

  constructor(size: number) {
    this.storage = size === 0 ? null : new Array<E>(size);
  }

  static with<E>(elem: E): Vector<E> {
    const vector = new Vector<E>(1);
    vector.storage![0] = elem;
    return vector;
  }

  first(): E {
    return this.storage![0];
  }
}

class Constraint {
  declare strength: number;

  constructor(strength: number) {
    this.strength = strength;
  }
}

export function work(seed: number): number {
  const vector = new Vector<Constraint>(1);
  vector.storage![0] = new Constraint(seed);
  return vector.first().strength;
}
