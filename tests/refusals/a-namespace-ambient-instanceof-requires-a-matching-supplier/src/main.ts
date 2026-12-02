// expect: a read of ambient `C` declared as `typeof C` whose runtime supplier has type `number`
class Real { marker: number = 7; }
const C: number = 4;
namespace Subject {
    declare class C { other: number; }
    export function test(x: Real): boolean { return x instanceof C; }
}
export function probe(): boolean {
    try { return Subject.test(new Real()); } catch { return true; }
}
export function control(): boolean { return new Real() instanceof Real; }
