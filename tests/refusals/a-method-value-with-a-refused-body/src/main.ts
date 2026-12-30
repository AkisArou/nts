// expect: it calls `@methodValue:Receiver#read`, and `Object.setPrototypeOf`
// control: exports.control() === 4

class Receiver {
  count = 4;
  read(): number {
    Object.setPrototypeOf(this, null);
    return this.count;
  }
  readDirect(): number { return this.count; }
}

export function viaRead(): number {
  const receiver = new Receiver();
  const method = receiver.read;
  return method.call(receiver);
}

export function control(): number {
  const receiver = new Receiver();
  const method = receiver.readDirect;
  return method.call(receiver);
}
