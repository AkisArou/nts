// `await` at module scope in each kind of statement that can hold one: between
// two statements, in a block, a loop, a `switch`, a destructuring declaration, a
// `for await` and a `try` with a `catch` and a `finally`. The module's bindings
// are read before and after each wait, and the reads agree with node.
//
// The control is `a-module-chain-that-never-waits`: with no `await` at module
// scope the initializer is the straight call it always was.

const wait = (ms: number, v: number) =>
  new Promise<number>((resolve) => { setTimeout(() => resolve(v), ms); });
async function fails(message: string): Promise<number> { await 0; throw new Error(message); }
async function twice(text: string): Promise<string> { await 0; return text + text; }
function check(n: number): string { if (n > 2) throw new RangeError("too " + n); return "ok" + n; }

console.log("start");
const first = await wait(1, 10);
console.log("first", first);
{ const inner = await wait(1, 5); let text = "in" + inner; await 0; console.log("block", text, first + inner); }

let total = 0;
for (let i = 0; i < 3; i++) { total += await wait(1, i); if (i === 1) continue; console.log("loop", i, total); }
outer: for (const a of [1, 2, 3]) {
  for (const b of [10, 20]) { if ((await wait(0, a * b)) === 40) break outer; console.log("nested", a, b); }
}
let n = 3;
while (n-- > 0) { await 0; }
do { n = await wait(0, n + 2); } while (n < 4);
console.log("n", n);

if (await wait(0, 1)) console.log("then"); else console.log("else");
switch (await wait(0, 2)) {
  case 1: console.log("one"); break;
  case 2: console.log("two", await wait(0, 22));
  default: console.log("fell through");
}

try { await fails("one"); console.log("not reached"); }
catch (error) { console.log("caught", (error as Error).message, total); }
finally { await 0; console.log("finally"); }
try { try { await fails("two"); } finally { console.log("inner finally", await wait(0, 7)); } }
catch (error) { console.log("outer catch", (error as Error).message); }

const seen: string[] = [];
for (let i = 0; i < 5; i++) {
  const label = "i" + i;
  try { seen.push((await twice(label)) + check(i)); if (i === 1) continue; }
  catch (error) { seen.push(label + (error as Error).message); if (i === 4) break; }
  finally { seen.push(await twice("f")); }
}
console.log("seen", seen.join());

async function* values(): AsyncGenerator<string> { yield "g1"; await 0; yield "g2"; }
for await (const value of values()) { console.log("yielded", value); await 0; }
for await (const value of [wait(2, 1), wait(1, 2)]) console.log("settled", value);

const { a, b: [c, d] } = await Promise.resolve({ a: "A", b: [1, 2] });
console.log("taken apart", a, c, d);
console.log("sum", (await wait(0, 1)) + (await wait(1, 2)) * 3, [await wait(0, 3), 4].length, `t${await wait(0, 9)}`);
console.log("end");

export {};
