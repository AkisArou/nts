// Control for refusals/an-interface-call-without-a-dispatch-supplier. The same
// handler and helper run with a concrete supplier that throws for some inputs.

interface Provider {
  read(n: number): number;
}

function guarded(provider: Provider, n: number): number {
  try { return provider.read(n); } catch { return -1; }
}

function relay(provider: Provider, n: number): number {
  if (n === 0) throw new RangeError("zero");
  return provider.read(n);
}

function guardedRelay(provider: Provider, n: number): number {
  try { return relay(provider, n); } catch { return -1; }
}

class Source implements Provider {
  read(n: number): number {
    if (n < 0) throw new RangeError("negative");
    return n + 7;
  }
}

export function direct(n: number): number {
  return guarded(new Source(), n);
}

export function throughHelper(n: number): number {
  return guardedRelay(new Source(), n);
}
