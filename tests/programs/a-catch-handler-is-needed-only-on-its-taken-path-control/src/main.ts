// Both calls to reportError require an exception path. A subscriber can
// throw without reaching either missing call, and both normal and handled
// completion still run the finally body.
// expect-ir: all: no call.extern(nts_refused) in Holder#publish
// expect-ir: all: no call.extern(nts_refused) in probe
let observed = 0;
interface Scheduler { reportError(error: unknown): void; }
class Scheduler { reportError(_error: unknown): void { observed = 91; } }
const scheduler = new Scheduler();

function reportError(error: unknown): void {
  scheduler.reportError(error);
}

class Holder {
  constructor(readonly subscribers: ((n: number) => void)[]) {}

  publish(n: number): void {
    try {
      for (let i = 0; i < this.subscribers.length; i++) {
        const callback = this.subscribers[i];
        if (callback === undefined) continue;
        callback(n);
      }
    } catch (error) {
      observed = n + 90;
      try {
        if (n > 20) throw error;
        observed += 2;
      } catch (nested) {
        reportError(nested);
        observed += 200;
      }
    } finally {
      try {
        if (n < -20) throw n;
      } catch (error) {
        reportError(error);
      }
      observed += 3;
    }
  }
}

const holder = new Holder([(n: number): void => {
  if (n > 5) throw n;
  observed = n + 1;
}]);

export function probe(n: number): number {
  observed = 0;
  holder.publish(n < -20 || n > 20 ? 0 : n);
  return observed;
}
