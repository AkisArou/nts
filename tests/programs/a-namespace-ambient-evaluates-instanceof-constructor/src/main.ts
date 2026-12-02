namespace Actual {
    export class C {}
    export function make(): C { seen = 0; return new C(); }
}
type Supplier = typeof Actual;
let seen = 0;
function key(): "C" { seen++; return "C"; }

namespace Inside {
    declare const Actual: Supplier;
    export function subject(): number {
        seen = 0;
        const answer = Actual.make() instanceof Actual[key()];
        return 10 * Number(answer) + seen;
    }

    export function testGrouping(): boolean {
        return Actual.make() instanceof (Actual.C);
    }

    export function testNonNull(): boolean {
        return Actual.make() instanceof Actual.C!;
    }

    export function testSatisfies(): boolean {
        return Actual.make() instanceof (Actual.C satisfies Supplier["C"]);
    }
}

export function arm(): number { return Inside.subject(); }
export function control(): number {
    seen = 0;
    const value = Actual.make();
    key();
    return 10 * Number(value instanceof Actual.C) + seen;
}
export function grouping(): boolean { return Inside.testGrouping(); }
export function nonNull(): boolean { return Inside.testNonNull(); }
export function satisfies(): boolean { return Inside.testSatisfies(); }

console.log(arm(), control(), grouping(), nonNull(), satisfies());
