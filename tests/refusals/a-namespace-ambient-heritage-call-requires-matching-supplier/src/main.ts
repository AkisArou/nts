// expect: a read of ambient `makeBase` declared as `() => BaseCtor` whose runtime supplier has type `number`

class Base { value(): number { return 7; } }
type BaseCtor = typeof Base;
const makeBase: number = 4;
namespace Inside {
    declare function makeBase(): BaseCtor;
    export class Child extends makeBase() {
        static marker = 7;
    }
    export function subject(): number { return Child.marker; }
}

export function arm(): number { return Inside.subject(); }
