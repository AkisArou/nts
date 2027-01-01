// `++Child[key]`, with the key an ambient `declare const`, updates the slot of
// `Child` and leaves the inherited one of `Base`. It was refused while a class
// had no slot for a field it only inherits. The control reads the base's.
class Base { static marker = 7; }
class Child extends Base {}
const key = "marker";

namespace Subject {
    declare const key: "marker";
    export function update(): number { return ++Child[key]; }
}

export function subject(): number { return Subject.update(); }
export function control(): number { return Base.marker; }
