class Picker<V> {
  constructor(readonly stored: V) {}

  pick<T>(value: number, throws: boolean): number {
    if (throws) throw 22;
    return value;
  }
}

// The ordinary body exists. Its generic method has no raising copy.
export function present(n: number): number {
  return new Picker(n).pick<number>(n, n > 20);
}
