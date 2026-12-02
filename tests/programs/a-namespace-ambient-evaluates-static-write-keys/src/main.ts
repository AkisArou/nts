let seen = 0;
class Actual {
    static field = 7;
}
type Supplier = typeof Actual;

    const key = "field";
    type Key = typeof key;
    function nextKey(): Key { seen = seen * 10 + 1; return key; }
    function argument(): number { seen = seen * 10 + 2; return 3; }

    namespace ThroughReceiver {
        declare const Actual: Supplier;
        export function testReceiver(): number {
            seen = 0;
            Actual[nextKey()] = argument(); return Actual.field * 100 + seen;
        }
    }
    namespace ThroughKey {
        declare const key: Key;
        export function testKey(): number {
            seen = 0;
            Actual[key] = argument(); return Actual.field * 100 + seen;
        }
    }
    export function computed(): number { return ThroughReceiver.testReceiver(); }
    export function keyOnly(): number { return ThroughKey.testKey(); }
    export function computedControl(): number {
        seen = 0;
        nextKey();
        Actual.field = argument(); return Actual.field * 100 + seen;
    }
    export function keyOnlyControl(): number {
        seen = 0;
        Actual.field = argument(); return Actual.field * 100 + seen;
    }
