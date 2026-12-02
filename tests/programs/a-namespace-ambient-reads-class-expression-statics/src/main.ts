const C = class {
    static marker = 7;
    static get() { return 9; }
};
type Supplier = typeof C;

class Base {
    value(): number { return 11; }
}
type BaseSupplier = typeof Base;

namespace Inside {
    declare const C: Supplier;
    declare const Base: BaseSupplier;
    export class Child extends Base {}
    export function read(): number { return C.marker; }
    export function call(): number { return C.get(); }
    export function heritage(): number { return new Child().value(); }
}

export function armRead(): number { return Inside.read(); }
export function armCall(): number { return Inside.call(); }
export function controlRead(): number { return C.marker; }
export function controlCall(): number { return C.get(); }
export function armHeritage(): number { return Inside.heritage(); }
export function controlHeritage(): number { return new Base().value(); }
