const value = 29;
const absent: number = 47;
class Outer {
    static value: number = 31;
}
namespace Outer {
    export declare const absent: undefined;

    export namespace Inner {
        declare const value: number;
        export function read(): number { return value; }
    }

    export function readProperty(): string { return typeof absent; }
}

export function bare(): number { return Outer.Inner.read(); }
export function bareControl(): number { return value; }
export function property(): string { return Outer.readProperty(); }
export function propertyControl(): string { return typeof undefined; }
export function exportedValueControl(): number { return Outer.value; }
export function lexicalAbsentControl(): string { return typeof absent; }
