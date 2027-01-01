// expect: NTS1001 a member of a value that may be a class or an object
//
// A class's `kind` is a function of the module and an object's is its own, so
// one site cannot reach both. The control's union holds classes alone.
class Local {
  static kind(): string {
    return "local";
  }
}
class Remote {
  static kind(): string {
    return "remote";
  }
}
const plain = {
  kind(): string {
    return "plain";
  },
};

function mixed(from: typeof Local | typeof plain): string {
  return from.kind();
}

export function classOrObject(n: number): string {
  return mixed(n > 0 ? Local : plain);
}

function classes(from: typeof Local | typeof Remote): string {
  return from.kind();
}

export function eitherClass(n: number): string {
  return classes(n > 0 ? Local : Remote);
}
