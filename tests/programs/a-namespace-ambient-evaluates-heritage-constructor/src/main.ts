namespace Actual {
    export class Base { value(): number { return 7; } }
}
type Supplier = typeof Actual;
let seen = 0;
function key(): "Base" { seen++; return "Base"; }

namespace Inside {
    declare const Actual: Supplier;
    class Indexed extends Actual[key()] {}
    class Grouped extends (Actual.Base) {}
    class NonNull extends Actual.Base! {}
    class Satisfied extends (Actual.Base satisfies Supplier["Base"]) {}

    export function readIndexed(): number { return new Indexed().value() * 10 + seen; }
    export function readWrappers(): number {
        return new Grouped().value() + new NonNull().value() + new Satisfied().value();
    }
}

export function indexed(): number { return Inside.readIndexed(); }
export function wrappers(): number { return Inside.readWrappers(); }
class Direct extends Actual.Base {}
export function control(): number {
    const before = seen;
    key();
    const result = new Direct().value() * 10 + seen - before;
    seen = before;
    return result;
}

console.log(indexed(), wrappers(), control());
