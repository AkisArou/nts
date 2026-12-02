const key = "Inner";
namespace Outer {
    export namespace Inner {
        export function get(seen: number): number { return seen * 10 + 7; }
    }
}
namespace Subject {
    declare const key: "Inner";
    export function subject(): number {
        let seen = 0;
        return Outer[(++seen, key)].get(seen) + seen;
    }
}
export function arm(): number { return Subject.subject(); }
export function control(): number {
    let seen = 0;
    ++seen;
    return Outer.Inner.get(seen) + seen;
}
