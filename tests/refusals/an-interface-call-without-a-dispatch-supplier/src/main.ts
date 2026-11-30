// expect: `guarded` cannot be compiled because it calls `Provider#read`, and no class in this program implements it
// The ordinary callee is unavailable both under a local handler and in a
// helper that propagates to its caller. The control supplies the interface in
// programs/an-interface-call-with-a-dispatch-supplier.

interface Provider {
  read(n: number): number;
}

export function guarded(provider: Provider, n: number): number {
  try { return provider.read(n); } catch { return -1; }
}

function relay(provider: Provider, n: number): number {
  if (n === 0) throw new RangeError("zero");
  return provider.read(n);
}

export function guardedRelay(provider: Provider, n: number): number {
  try { return relay(provider, n); } catch { return -1; }
}
