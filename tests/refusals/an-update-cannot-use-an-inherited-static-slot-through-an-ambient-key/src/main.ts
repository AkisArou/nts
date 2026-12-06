// expect: a computed static member whose binding `Child`
class Base { static marker = 7; }
class Child extends Base {}
const key = "marker";

namespace Subject {
    declare const key: "marker";
    export function update(): number { return ++Child[key]; }
}

export function subject(): number { return Subject.update(); }
export function control(): number { return Base.marker; }
