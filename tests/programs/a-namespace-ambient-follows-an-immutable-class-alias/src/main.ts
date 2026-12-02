class Actual {
    static marker: number = 7;
    static get(): number { return 9; }
}
const First = Actual;
const C = (First as typeof Actual);
type Supplier = typeof C;
namespace Subject {
    declare const C: Supplier;
    export function field(): number { return C.marker; }
    export function method(): number { return C.get(); }
}

export function readField(): number { return Subject.field(); }
export function readMethod(): number { return Subject.method(); }
export function fieldControl(): number { return C.marker; }
export function methodControl(): number { return C.get(); }
