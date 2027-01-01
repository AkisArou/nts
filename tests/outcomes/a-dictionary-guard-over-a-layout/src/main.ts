interface Q { x: number; y: number }
function is(v: unknown): v is Record<string, unknown> { return typeof v === "object" && v !== null; }
function f(a: unknown): string { return is(a) ? Object.keys(a).join() : "no"; }
const q: Q = { x: 1, y: 2 };
const control: Record<string, unknown> = { x: 1, y: 2 };
console.log(f(control));
console.log(f(q));
