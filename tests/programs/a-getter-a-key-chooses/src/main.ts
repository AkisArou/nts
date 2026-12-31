// A key chooses a getter or a setter as it chooses a field, and one that throws
// is caught by the `try` around the access. What an access may run was found by
// the one name its key has, so a key with several named no accessor and the
// `try` was compiled as if nothing in it could throw.

class Gauge {
  plain = 1;
  reads = 0;
  get counted(): number { return ++this.reads; }
  get broken(): number { throw new RangeError("broken"); }
  get kept(): number { return this.plain * 2; }
  set kept(v: number) { if (v < 0) throw new SyntaxError(`kept ${v}`); this.plain = v; }
}
const gauge = new Gauge();
function read(g: Gauge, k: "plain" | "counted" | "broken"): string {
  try { return String(g[k]); } catch (e) { return (e as Error).name; }
}
for (const k of ["plain", "counted", "broken", "counted"] as const) console.log(read(gauge, k));

function write(g: Gauge, k: "plain" | "kept", v: number): string {
  try { g[k] = v; return `${g.plain}`; } catch (e) { return `${(e as Error).message} ${g.plain}`; }
}
function add(g: Gauge, k: "plain" | "kept", v: number): string {
  try { g[k] += v; return `${g.plain}`; } catch (e) { return `${(e as Error).message} ${g.plain}`; }
}
for (const k of ["plain", "kept"] as const) console.log(`${write(gauge, k, 4)} ${add(gauge, k, 1)} ${add(gauge, k, -99)}`);

const literal = { b: 1, get a(): number { throw new RangeError("a"); } };
function byKeys(): number {
  let total = 0;
  for (const k of Object.keys(literal) as (keyof typeof literal)[]) total += literal[k];
  return total;
}
function byForIn(): number {
  let total = 0;
  for (const k in literal) total += literal[k as keyof typeof literal];
  return total;
}
for (const f of [byKeys, byForIn]) try { console.log(f()); } catch (e) { console.log((e as Error).message); }

function through<T extends Gauge, K extends "plain" | "broken">(g: T, k: K): string {
  try { return String(g[k]); } catch (e) { return (e as Error).message; }
}
console.log(`${through(gauge, "plain")} ${through(gauge, "broken")}`);
