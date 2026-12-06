class Base { static marker = 7; }
class Child extends Base {}
const key = "marker";
namespace Subject {
    declare const key: "marker";
    export function unary(): number { return -Child[key]; }
    export function plain(): number { return Child[key]; }
}
export function subject(): number { return Subject.unary(); }
export function plainControl(): number { return Subject.plain(); }
export function dotControl(): number { return -Child.marker; }
