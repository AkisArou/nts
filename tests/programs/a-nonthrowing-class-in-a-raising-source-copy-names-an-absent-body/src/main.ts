// A guarded interface call seeds the raising family. The concrete copy for
// Quiet must call its ordinary body, since Quiet cannot raise. The control
// calls the same method directly instead of through the guarded helper.
interface Wakeable { then(resolve: () => unknown, reject: () => unknown): unknown }
function invoke(value: Wakeable): number {
  value.then(() => undefined, () => undefined);
  return 11;
}
function run(value: Wakeable): number {
  try { value.then(() => undefined, () => undefined); return invoke(value); } catch { return 17; }
}
class Exact implements Wakeable {
 constructor(private n: number) {}
 then(resolve: () => unknown, reject: () => unknown): unknown { if (this.n < 0) throw new Error("bad"); return resolve(); }
}


class Quiet implements Wakeable {
  then(_resolve: () => unknown, _reject: () => unknown): unknown { return undefined; }
}
export function missing(n: number): number { return run(new Quiet()) + n; }
export function control(n: number): number { new Quiet().then(() => undefined, () => undefined); return 11 + n; }
