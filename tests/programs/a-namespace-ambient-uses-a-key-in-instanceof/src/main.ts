namespace Actual {
    export class C {}
    export function make(): C { return new C(); }
}
const key = "C";
type Key = typeof key;
namespace Inside {
    declare const key: Key;
    export function subject(): boolean { return Actual.make() instanceof Actual[key]; }
}
export function arm(): boolean { return Inside.subject(); }
export function control(): boolean { return Actual.make() instanceof Actual.C; }
