import { incoming, increment, lexicalNumber, readExportedLexical } from "./supplier.ts";

const NaN = 5;
const Math = { floor: (n: number): number => n + 100 };

namespace Subject {
    declare const NaN: number;
    declare const Math: { floor: (n: number) => number };
    declare const Infinity: number;
    declare const incoming: number;
    declare const increment: (n: number) => number;

    export function subjectSource(n: number): number { return NaN + n; }
    export function subjectMath(n: number): number { return Math.floor(n); }
    export function subjectGlobal(n: number): boolean { return Infinity > n; }

    export function subjectShorthand(n: number): number {
        const captured = { NaN };
        return captured.NaN + n;
    }

    export function subjectImport(n: number): number { return incoming + n; }
    export function subjectCall(n: number): number { return increment(n); }

    export function subjectShadowed(NaN: number): number {
        return (() => NaN)();
    }

    export function subjectHoisted(): string {
        function read(): string { return typeof NaN; }
        const before = read();
        var NaN: number = 11;
        return before + ":" + read() + ":" + NaN;
    }

    export function subjectDefaultValue(x: number = NaN): number {
        var NaN: number = 53;
        return x + NaN;
    }
}

export function source(n: number): number { return Subject.subjectSource(n); }
export function sourceControl(n: number): number { return NaN + n; }
export function math(n: number): number { return Subject.subjectMath(n); }
export function mathControl(n: number): number { return Math.floor(n); }
export function global(n: number): boolean { return Subject.subjectGlobal(n); }
export function globalControl(n: number): boolean { return Infinity > n; }
export function shadowed(n: number): number { return Subject.subjectShadowed(n); }
export function shadowedControl(n: number): number { return (() => n)(); }
export function hoisted(): string { return Subject.subjectHoisted(); }
export function hoistedControl(): string { return "undefined:number:11"; }
export function defaultValue(): number { return Subject.subjectDefaultValue(); }
export function defaultControl(): number { return Subject.subjectDefaultValue(5); }
export function shorthand(n: number): number { return Subject.subjectShorthand(n); }
export function shorthandControl(n: number): number { return NaN + n; }
export function imported(n: number): number { return Subject.subjectImport(n); }
export function importControl(n: number): number { return incoming + n; }
export function called(n: number): number { return Subject.subjectCall(n); }
export function callControl(n: number): number { return increment(n); }
export function exported(n: number): number { return readExportedLexical(n); }
export function exportedControl(n: number): number { return lexicalNumber + n; }
