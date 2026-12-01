// expect: a read of ambient `C` declared as `typeof A` whose runtime supplier has type `typeof C`
class A { static tag: number = 23; }
class C { static tag: string = "keep"; }
namespace Subject {
    declare const C: typeof A;
    export function store(): void { C.tag = 7; }
    export function storeBracket(): void { (C)["tag"] = 7; }
}
export function write(): string { Subject.store(); return C.tag; }
export function bracket(): string { Subject.storeBracket(); return C.tag; }
export function control(): number { A.tag = 7; return A.tag; }
