// run: check
// The callable can carry undefined until a caller asks for a typed object.
// Node can observe that value without asking for an object.
let calls = 0;

class C {
  returnThis(): C {
    calls += 1;
    return this;
  }
}

export function readsResult(): string {
  const c = new C();
  const f = c.returnThis;
  try {
    return typeof (f() as unknown);
  } catch (e) {
    return (e as Error).name;
  }
}

export function discardsResult(): number {
  calls = 0;
  const c = new C();
  const f = c.returnThis;
  f();
  return calls;
}

export function suppliesReceiver(): string {
  const c = new C();
  const f = c.returnThis;
  return typeof (f.call(c) as unknown);
}
