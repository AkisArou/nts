interface Q { x: number; y: number }
function assert(v: unknown): asserts v is Record<string, unknown> {
    if (typeof v !== "object" || v === null) throw new TypeError("object required");
}
function read(v: unknown): string { assert(v); return Object.keys(v).join(); }
const q: Q = { x: 1, y: 2 };
const control: Record<string, unknown> = { x: 1, y: 2 };
console.log(read(control));
console.log(read(q));
