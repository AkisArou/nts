// expect: a static member of an erased ambient without a supported runtime target
class A { static marker: number = 23; }
class Base { static marker: number = 7; }
class C extends Base {}

namespace Subject {
    declare const C: typeof A;
    export function store(): void { C.marker = 11; }
    export function read(): number { return C.marker; }
}

export function write(): number {
    Subject.store();
    return Base.marker;
}
export function control(): number { return Subject.read(); }
