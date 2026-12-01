// expect: NTS1001 `n`, a name from an enclosing scope
//
// The literal is allocated at the same layout that views Plain. Its captures
// need their own concrete supplier layout (#1266). The control throughPlain
// still sees Plain's method through the unchanged interface.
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
