// expect: a static member of an erased ambient without a supported runtime target
class Actual { static marker = 7; static get() { return 9; } }
class Replacement { static marker = 17; static get() { return 19; } }

let supplier = Actual;
function replace() { supplier = Replacement; }
type Supplier = typeof supplier;
namespace Subject {
    declare const supplier: Supplier;
    export function read() { return supplier.get() + supplier.marker; }
}
export function arm() {
    replace();
    return Subject.read();
}
export function control() {
    replace();
    return Replacement.get() + Replacement.marker;
}
export function directClass() { return Actual.get() + Actual.marker; }
