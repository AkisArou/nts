interface Q { x: number; y: number }
type Dict = Record<string, unknown>;
function is(v: unknown): v is Dict { return typeof v === "object" && v !== null; }
function read(v: Q | Dict): string { return is(v) ? Object.keys(v).join() : "no"; }
const q: Q = { x: 1, y: 2 };
const control: Record<string, unknown> = { x: 1, y: 2 };
console.log(read(control));
console.log(read(q));
