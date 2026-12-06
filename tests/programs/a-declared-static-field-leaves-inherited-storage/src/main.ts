class A { static marker = 23; }
class Base { static marker = 7; }
namespace Holder { export class Actual extends Base { declare static marker: number; } }
class Override extends Base { static marker = 11; }
const qualified: typeof A = Holder.Actual;
const overriding: typeof A = Override;
const key = "marker";
namespace Subject {
    declare const key: "marker";
    export function own(): number { return overriding[key]; }
    export function read(): number { return qualified[key]; }
}
export function subject(): number { return Subject.read(); }
export function control(): number { return Base.marker; }
export function overrideControl(): number { return Subject.own(); }
