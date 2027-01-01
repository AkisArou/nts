class Out<T> {
  readonly held: T[] = [];
  push(value: T): void { this.held.push(value); }
}
class State<I, O> {
  readonly out = new Out<O>();
  readonly into = new Out<I>();
}
class Stream<I, O> {
  tagged?: number = 1;
  #state = new State<I, O>();

  get out(): Out<O> {
    if (!("tagged" in this) || !Object.hasOwn(this, "tagged")) throw new TypeError("no tag");
    return this.#state.out;
  }
  get into(): Out<I> { return this.#state.into; }

  has(key: string): boolean { return key in this && Object.hasOwn(this, key); }
}
class Decode {
  #inner = new Stream<Uint8Array, string>();
  get out(): Out<string> { return this.#inner.out; }
  get into(): Out<Uint8Array> { return this.#inner.into; }
}
class Encode {
  #inner = new Stream<string, Uint8Array>();
  get out(): Out<Uint8Array> { return this.#inner.out; }
  get into(): Out<string> { return this.#inner.into; }
}

export function streamValues(n: number): string {
  const decoder = new Decode();
  const encoder = new Encode();
  const numeric = new Stream<number, number>();
  decoder.out.push("a");
  decoder.into.push(new Uint8Array(2));
  encoder.out.push(new Uint8Array(3));
  encoder.into.push("bcd");
  numeric.out.push(n);
  return [
    decoder.out.held[0], decoder.into.held[0].length, encoder.out.held[0].length,
    encoder.into.held[0], numeric.out.held[0], numeric.has("tagged"), numeric.has("missing"),
  ].join();
}
