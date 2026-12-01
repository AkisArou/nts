// expect: a read of ambient `NaN` declared as `number` whose runtime supplier has type `string`
let NaN: string = "source";
namespace Local {
    declare const NaN: number;
    export function read(): number { return NaN; }
}
export function subject(): number { return Local.read(); }
export function control(): string { return NaN; }
