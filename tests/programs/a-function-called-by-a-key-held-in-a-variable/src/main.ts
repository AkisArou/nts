// `o[k](...)` where the field the key names holds a function: it is given the
// object as its `this`, and a throw in it is caught around the call.

type Ops = { double: (a: number) => number; half: (a: number) => number; fail: (a: number) => number };
const ops: Ops = { double: (a) => a * 2, half: (a) => a / 2, fail: (a) => { throw new RangeError(`fail ${a}`); } };
const order: (keyof Ops)[] = ["double", "half", "fail"];

export function run(which: number, value: number): string {
  const k = order[Math.abs(Math.trunc(which)) % 3] ?? "half";
  try { return String(ops[k](value)); } catch (e) { return (e as Error).message; }
}

interface Counter { n: number; up: (this: Counter, by: number) => number; down: (this: Counter, by: number) => number }
const counter: Counter = {
  n: 5,
  up: function (this: Counter, by: number) { return (this.n += by); },
  down: function (this: Counter, by: number) { return (this.n -= by); },
};
function step(k: "up" | "down", by: number): number { return counter[k](by); }
console.log(`${step("up", 1)} ${step("up", 2)} ${step("down", 4)} ${counter.n}`);

const handlers: { [K in "x" | "y"]?: (n: number) => string } = { x: (n) => `x${n}` };
function handled(k: "x" | "y"): string { return handlers[k]?.(2) ?? "none"; }
console.log(`${handled("x")} ${handled("y")}`);

interface Events { click: number; key: string; done: { ok: boolean } }
function on<K extends keyof Events>(events: Events, k: K, f: (event: Events[K]) => void): void { f(events[k]); }
const events: Events = { click: 4, key: "enter", done: { ok: true } };
on(events, "click", (n) => console.log(n + 1));
on(events, "key", (s) => console.log(s.length));
on(events, "done", (d) => console.log(d.ok));
