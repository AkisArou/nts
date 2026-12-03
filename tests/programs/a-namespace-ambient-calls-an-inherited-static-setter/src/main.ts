let seen = 0;
class Base { static get x(): number { return seen; } static set x(v: number) { seen = v; } }
class C extends Base {}
type Supplier = typeof C;
namespace Subject {
  declare const C: Supplier;
  export function read(): number { C.x = 7; return C.x; }
}
export function arm() { return Subject.read(); }
export function control() { C.x = 7; return C.x; }
