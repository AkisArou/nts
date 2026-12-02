class C {
    static marker = 7;
    static get() { return 9; }
}
type Supplier = typeof C;
const key = "get";
const field = "marker";
let reads = 0;

function nextKey(): "get" {
    reads++;
    return key;
}

namespace Inside {
    declare const C: Supplier;
    export function call(): number { return C[key](); }
    export function keyed(): number { return C[nextKey()](); }
    export function store(): number {
        C[field] += 1;
        const answer = C[field];
        C[field] = 7;
        return answer;
    }
}

export function arm(): number { return Inside.call(); }
export function control(): number { return C[key](); }
export function effect(): number {
    reads = 0;
    return Inside.keyed() * 10 + reads;
}
export function effectControl(): number {
    reads = 0;
    const selected = nextKey();
    return C[selected]() * 10 + reads;
}
export function readAndWrite(): number { return Inside.store(); }
export function readAndWriteControl(): number {
    C.marker += 1;
    const answer = C.marker;
    C.marker = 7;
    return answer;
}
