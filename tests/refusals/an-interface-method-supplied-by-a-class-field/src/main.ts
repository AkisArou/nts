// expect: an interface method `read` supplied by a function-valued field of `Source` has no dispatch row (see #1247)
// A function-valued class field and a prototype method both satisfy Provider.
// The array lets either receiver reach the same call site. The control changes
// only Source.read to a prototype method.

interface Provider { read(n: number): number; }

function guarded(provider: Provider, n: number): number {
  try { return provider.read(n); } catch { return -1; }
}

function plain(provider: Provider, n: number): number {
  return provider.read(n);
}

class Source implements Provider {
  read = (n: number): number => {
    if (n < 0) throw new RangeError("negative");
    return n + 7;
  };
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
