namespace Actual {
    export class C { value(): number { return 7; } }
}
const key = "C";
type Key = typeof key;
namespace Inside {
    declare const key: Key;
    class Child extends Actual[key] {}
    export function subject(): number { return new Child().value(); }
}
class Direct extends Actual[key] {}
export function arm(): number { return Inside.subject(); }
export function control(): number { return new Direct().value(); }
