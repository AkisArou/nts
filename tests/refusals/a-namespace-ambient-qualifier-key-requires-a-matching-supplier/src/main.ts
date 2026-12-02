// expect: a read of ambient `key` declared as `"Inner"` whose runtime supplier has type `number`
const key: number = 4;
namespace Outer {
    export namespace Inner { export function get() { return 7; } }
}
namespace Subject {
    declare const key: "Inner";
    export function subject(): number { return Outer[key].get(); }
}
export function arm() { return Subject.subject(); }
export function control() { return Outer.Inner.get(); }
