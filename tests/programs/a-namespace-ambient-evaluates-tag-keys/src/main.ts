namespace Actual {
    export function tag(chunks: TemplateStringsArray, value: number): number {
        return chunks[0].length * 100 + value + seen;
    }
}
type Supplier = typeof Actual;
const key = "tag";
type Key = typeof key;
let seen = 0;
function nextKey(): Key { seen = seen * 10 + 1; return key; }
function substitute(): number { seen = seen * 10 + 2; return 3; }

namespace ThroughReceiver {
    declare const Actual: Supplier;
    export function runReceiver(): number {
        seen = 0;
        return Actual[nextKey()]`hello${substitute()}`;
    }
}
namespace ThroughKey {
    declare const key: Key;
    export function runKey(): number {
        seen = 0;
        return Actual[key]`hello${substitute()}`;
    }
}

export function computed(): number { return ThroughReceiver.runReceiver(); }
export function keyOnly(): number { return ThroughKey.runKey(); }
export function computedControl(): number {
    seen = 0;
    nextKey();
    return Actual.tag`hello${substitute()}`;
}
export function keyOnlyControl(): number {
    seen = 0;
    return Actual.tag`hello${substitute()}`;
}
