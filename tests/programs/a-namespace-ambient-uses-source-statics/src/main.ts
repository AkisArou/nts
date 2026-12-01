class A {
    static marker: number = 23;
    static get doubled(): number { return 46; }
    static get(): number { return 25; }
    static mayRaise(n: number): number { return n; }
}

class C {
    static marker: number = 7;
    static get doubled(): number { return 14; }
    static get(): number { return 9; }
    static mayRaise(n: number): number {
        if (n < 0) throw new Error("source static");
        return n + 1;
    }
}

namespace Subject {
    declare const C: typeof A;
    export function field(): number { return C.marker; }
    export function method(): number { return C.get(); }
    export function bracket(): number { return (C)["marker"] + (C["get"])(); }
    export function accessor(): number { return C.doubled; }
    export function store(): void { C.marker = 11; }
    export function storeBracket(): void { (C)["marker"] = 11; }
    export function catchSource(n: number): number {
        try { return C.mayRaise(n); } catch { return 42; }
    }
}

export function readField(): number { return Subject.field(); }
export function readMethod(): number { return Subject.method(); }
export function readBracket(): number { return Subject.bracket(); }
export function readAccessor(): number { return Subject.accessor(); }
export function writeField(): number {
    Subject.store();
    const result = C.marker * 100 + A.marker;
    C.marker = 7;
    return result;
}
export function writeBracket(): number {
    Subject.storeBracket();
    const result = C.marker * 100 + A.marker;
    C.marker = 7;
    return result;
}
export function caught(n: number): number { return Subject.catchSource(n); }

export function fieldControl(): number { return C.marker; }
export function methodControl(): number { return C.get(); }
export function accessorControl(): number { return C.doubled; }
export function writeControl(): number {
    C.marker = 11;
    const result = C.marker * 100 + A.marker;
    C.marker = 7;
    return result;
}
export function caughtControl(n: number): number {
    try { return C.mayRaise(n); } catch { return 42; }
}
