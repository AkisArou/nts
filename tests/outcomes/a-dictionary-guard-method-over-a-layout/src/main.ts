interface Q { x: number; y: number }
class Guard {
    is(v: unknown): v is Record<string, unknown> { return typeof v === "object" && v !== null; }
}
function read(g: Guard, v: unknown): string { return g.is(v) ? Object.keys(v).join() : "no"; }
const q: Q = { x: 1, y: 2 };
const control: Record<string, unknown> = { x: 1, y: 2 };
console.log(read(new Guard(), control));
console.log(read(new Guard(), q));
