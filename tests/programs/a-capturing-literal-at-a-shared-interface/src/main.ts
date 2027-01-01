// A literal capturing a parameter, at an interface a class implements too. It has
// a layout of its own, so `throughPlain` still reads `Plain`'s method through the
// unchanged interface.
interface Reader {
  read(): number;
}

class Plain implements Reader {
  read(): number {
    return 7;
  }
}

export function throughPlain(n: number): number {
  const receiver: Reader = new Plain();
  return receiver.read() + n;
}

export function throughLiteral(n: number): number {
  const receiver: Reader = { read(): number { return n; } };
  return receiver.read();
}
