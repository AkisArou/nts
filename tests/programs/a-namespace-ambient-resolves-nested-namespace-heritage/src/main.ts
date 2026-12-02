const key = "Base";
let seen = 0;
function effect(): number { seen++; return seen; }
namespace Outer {
    export namespace Actual {
        export class Base { read(): number { return 7; } }
    }
}
namespace Trial {
    declare const key: "Base";
    export class Child extends Outer.Actual[(effect(), key)] {}
    export function subject(): number { return new Child().read() * 10 + seen; }
}
export function bracket(): number { return Trial.subject(); }
class Direct extends Outer.Actual.Base {}
export function direct(): number { return new Direct().read() * 10 + 1; }
