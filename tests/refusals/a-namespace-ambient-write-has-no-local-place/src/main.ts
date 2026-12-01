// expect: a write to erased ambient binding `value`
let value: number = 5;
namespace Local {
    declare let value: number;
    export function localAssign(n: number): void { value = n; }
    export function localCompound(n: number): void { value += n; }
    export function localUpdate(): void { value++; }
    export function read(): number { return value; }
}
export function assign(n: number): void { Local.localAssign(n); }
export function compound(n: number): void { Local.localCompound(n); }
export function update(): void { Local.localUpdate(); }
export function control(): number { return Local.read(); }
