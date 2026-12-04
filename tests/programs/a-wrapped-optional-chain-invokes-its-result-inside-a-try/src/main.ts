class Receiver {
  readonly value = 7;
  tag(_s: TemplateStringsArray): number { return this.value; }
  method(): number { return this.value; }
}
function find(n: number): Receiver | undefined { return n === 1 ? undefined : new Receiver(); }
export function tagControl(n: number): number {
  try { return (find(n)?.tag!)`example`; } catch { return -1; }
}
export function callControl(n: number): number {
  try { return (find(n)?.method!)(); } catch { return -1; }
}
export function direct(n: number): number { return find(n)?.method() ?? -1; }
console.log(tagControl(0), tagControl(1), callControl(0), callControl(1), direct(0), direct(1));

namespace N {
  export function tag(_: TemplateStringsArray, value: number): number { return value + 7; }
}
export function subject(n: number): number { return (N?.tag)`x${n}`; }
export function control(n: number): number { return N.tag`x${n}`; }
