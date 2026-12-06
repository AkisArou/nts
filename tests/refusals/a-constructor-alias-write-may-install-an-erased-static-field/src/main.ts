// expect: a computed static member whose binding `qualified`
class A { static marker = 23; }
class Base { static marker = 7; }
namespace Holder { export class Actual extends Base { declare static marker: number; } }
const qualified: typeof A = Holder.Actual;
const key = "marker";
namespace Subject {
    declare const key: "marker";
    export function read(): number { return qualified[key]; }
}
qualified.marker = 9;
export function subject(): number { return Subject.read(); }
export function control(): number { return Base.marker; }
