let seen = 0;
class Actual {
    static read(value: number): number { return seen * 10 + value; }
}
type Supplier = typeof Actual;

    const key = "read";
    type Key = typeof key;
    function nextKey(): Key { seen = seen * 10 + 1; return key; }
function forwardKey(value: Key): Key { seen = seen * 10 + 1; return value; }
    function argument(): number { seen = seen * 10 + 2; return 3; }

    namespace ThroughReceiver {
        declare const Actual: Supplier;
        export function testReceiver(): number {
            seen = 0;
            return Actual[nextKey()](argument());
        }
    }
    namespace ThroughKey {
        declare const key: Key;
        export function testKey(): number {
            seen = 0;
        const direct = Actual[key](argument());
        seen = 0;
        return direct + Actual[forwardKey(key)](argument());
        }
    }
    export function computed(): number { return ThroughReceiver.testReceiver(); }
    export function keyOnly(): number { return ThroughKey.testKey(); }
    export function computedControl(): number {
        seen = 0;
        nextKey();
        return Actual.read(argument());
    }
    export function keyOnlyControl(): number {
        seen = 0;
    const direct = Actual.read(argument());
    seen = 0;
    forwardKey(key);
    return direct + Actual.read(argument());
    }
