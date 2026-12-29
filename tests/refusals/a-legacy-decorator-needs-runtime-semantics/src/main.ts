// expect: NTS1001 a class decorator is not supported by this lowering yet
function decorate(value: typeof Box): typeof Box { return value; }
@decorate
class Box { read(): number { return 7; } }
export function read(): number { return new Box().read(); }

// Control: erase each decorator to leave the class definition and its method.
function member(_target: object, _key: string): void {}
function parameter(_target: object, _key: string, _index: number): void {}

class Member {
  @member
  read(): number { return 7; }
}

class Parameter {
  read(@parameter n: number): number { return n; }
}

export function readMember(): number { return new Member().read(); }
export function readParameter(n: number): number { return new Parameter().read(n); }
