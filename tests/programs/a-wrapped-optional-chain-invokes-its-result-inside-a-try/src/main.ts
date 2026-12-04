class Receiver {
  readonly value = 7;
  tag(_s: TemplateStringsArray): number { return this.value; }
  method(): number { return this.value; }
}
function find(n: number): Receiver | undefined { return n === 1 ? undefined : new Receiver(); }
type Finder = typeof find;
namespace Ambient {
  declare const find: Finder;
  export function tag(n: number): number {
    try { return (find(n)?.tag!)`example`; } catch { return -1; }
  }
  export function call(n: number): number {
    try { return (find(n)?.method!)(); } catch { return -1; }
  }
}
export function tagged(n: number): number { return Ambient.tag(n); }
export function called(n: number): number { return Ambient.call(n); }
export function tagControl(n: number): number {
  try { return (find(n)?.tag!)`example`; } catch { return -1; }
}
export function callControl(n: number): number {
  try { return (find(n)?.method!)(); } catch { return -1; }
}
export function direct(n: number): number { return find(n)?.method() ?? -1; }
console.log(tagged(0), tagged(1), called(0), called(1), tagControl(0), tagControl(1), callControl(0), callControl(1), direct(0), direct(1));
