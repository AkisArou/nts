let seen = 0;
class Actual {
    static field = 7;
}
type Supplier = typeof Actual;

    const key = "field";
    type Key = typeof key;
    function nextKey(): Key { seen = seen * 10 + 1; return key; }
    
    namespace ThroughReceiver {
        declare const Actual: Supplier;
        export function testReceiver(): number {
            seen = 0;
            return Actual[nextKey()] * 10 + seen;
        }
    }
    namespace ThroughKey {
        declare const key: Key;
        export function testKey(): number {
            seen = 0;
            return Actual[key];
        }
    }
    export function computed(): number { return ThroughReceiver.testReceiver(); }
    export function keyOnly(): number { return ThroughKey.testKey(); }
    export function computedControl(): number {
        seen = 0;
        nextKey();
        return Actual.field * 10 + seen;
    }
    export function keyOnlyControl(): number {
        seen = 0;
        return Actual.field;
    }
