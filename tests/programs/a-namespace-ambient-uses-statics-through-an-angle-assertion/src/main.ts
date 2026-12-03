class C { static x: number = 7; static get() { return 9; } }
type Supplier = typeof C;
namespace Subject {
  declare const C: Supplier;
  export function read(): number { return (<Supplier>C).x + (<Supplier>C).get(); }
}
export function arm() { return Subject.read(); }
export function control() { return (<Supplier>C).x + (<Supplier>C).get(); }
