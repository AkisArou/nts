// Control for refusals/an-interface-method-supplied-by-a-class-field.

interface Provider { read(n: number): number; }

function guarded(provider: Provider, n: number): number {
  try { return provider.read(n); } catch { return -1; }
}

function plain(provider: Provider, n: number): number {
  return provider.read(n);
}

class Source implements Provider {
  read(n: number): number {
    if (n < 0) throw new RangeError("negative");
    return n + 7;
  }
}

class Quiet implements Provider {
  read(n: number): number { return n; }
}

const all: Provider[] = [new Source(), new Quiet()];

export function caught(n: number): number {
  return guarded(all[n & 1], n);
}

export function ordinary(n: number): number {
  return plain(all[n & 1], n & 31);
}
