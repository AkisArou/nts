// The control of `a-getter-a-key-chooses`: the same accessors under the names
// their keys hold.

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
  try { return String(k === "plain" ? g.plain : k === "counted" ? g.counted : g.broken); } catch (e) { return (e as Error).name; }
}
for (const k of ["plain", "counted", "broken", "counted"] as const) console.log(read(gauge, k));

function write(g: Gauge, v: number): string {
  try { g["kept"] = v; return `${g.plain}`; } catch (e) { return `${(e as Error).message} ${g.plain}`; }
}
console.log(`${write(gauge, 4)} ${write(gauge, -1)}`);
