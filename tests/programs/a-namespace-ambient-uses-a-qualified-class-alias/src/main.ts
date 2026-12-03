namespace Holder { export class Actual { static marker = 7; static get() { return 9; } } }
const supplier = Holder.Actual;
type Supplier = typeof supplier;
namespace Subject {
    declare const supplier: Supplier;
    export function read() { return supplier.get() + supplier.marker; }
}
export function arm() { return Subject.read(); }
export function control() { return supplier.get() + supplier.marker; }
