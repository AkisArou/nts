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
  return Vector.with(new Constraint(seed)).first().strength;
}

// Exercise the same storage through the other construction routes.
class A {
  constructor(public strength: number) {}
}

class B {
  constructor(public label: string) {}
}

class Box<T> {
  constructor(public value: T) {}
}

class RouteVector<E> {
  declare storage: E[] | null;

  constructor(size: number) {
    this.storage = size === 0 ? null : new Array<E>(size);
  }

  static with<E>(elem: E, reject: boolean): RouteVector<E> {
    if (reject) throw new RangeError("rejected element");
    const vector = new RouteVector<E>(1);
    vector.storage![0] = elem;
    return vector;
  }

  static packed<E>(elem: E): RouteVector<Box<E>> {
    const vector = new RouteVector<Box<E>>(1);
    vector.storage![0] = new Box<E>(elem);
    return vector;
  }

  another(elem: E): RouteVector<E> {
    const vector = new RouteVector<E>(1);
    vector.storage![0] = elem;
    return vector;
  }

  first(): E {
    return this.storage![0];
  }
}

function packed<T>(value: T): RouteVector<Box<T>> {
  return RouteVector.packed(value);
}

function forward<T>(value: T, reject: boolean): RouteVector<T> {
  return RouteVector.with(value, reject);
}

export function staticInferred(seed: number): number {
  return RouteVector.with(new A(seed), false).first().strength;
}

export function staticExplicit(label: string): number {
  return RouteVector.with<B>(new B(label), false).first().label.length;
}

export function directA(seed: number): number {
  const vector = new RouteVector<A>(1);
  vector.storage![0] = new A(seed);
  return vector.first().strength;
}

export function directB(label: string): number {
  const vector = new RouteVector<B>(1);
  vector.storage![0] = new B(label);
  return vector.first().label.length;
}

export function instanceFactory(seed: number): number {
  return new RouteVector<A>(0).another(new A(seed)).first().strength;
}

export function nullableStorage(size: number): boolean {
  return new RouteVector<A>(size === 0 ? 0 : 1).storage === null;
}

export function nested(seed: number): number {
  return packed(new A(seed)).first().value.strength;
}

export function directNested(seed: number): number {
  const vector = new RouteVector<Box<A>>(1);
  vector.storage![0] = new Box<A>(new A(seed));
  return vector.first().value.strength;
}

export function catchStatic(seed: number): number {
  try {
    return RouteVector.with(new A(seed), seed < 0).first().strength;
  } catch {
    return 17;
  }
}

export function catchForwarded(seed: number): number {
  try {
    return forward(new A(seed), seed < 0).first().strength;
  } catch {
    return 17;
  }
}

export function catchControl(seed: number): number {
  try {
    if (seed < 0) throw new RangeError("rejected element");
    return directA(seed);
  } catch {
    return 17;
  }
}

class InferredVector<E> {
  declare storage: E[] | null;

  constructor(elem: E, size: number) {
    this.storage = size === 0 ? null : new Array<E>(size);
    if (this.storage !== null) this.storage[0] = elem;
  }

  first(): E {
    return this.storage![0];
  }
}

export function constructorInferred(seed: number): number {
  return new InferredVector(new A(seed), 1).first().strength;
}

export function constructorExplicit(seed: number): number {
  return new InferredVector<A>(new A(seed), 1).first().strength;
}
