// expect: a read of ambient `NaN` declared as `string` whose runtime supplier has type `number`
namespace Local {
    declare const NaN: string;
    export function read(): string { return NaN; }
}
export function subject(): string { return Local.read(); }
export function control(): boolean { return Number.isNaN(NaN); }
