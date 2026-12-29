// A `Set`'s element is tested before a field of it is read, since a wider view
// of the set may have stored anything (`hir::claims`). `idle` reads the tested
// element itself, so the read keeps its proof that every stored layout holds
// `busy` in that place (`interface_access::read_contracts`).
//
// The control, `idleOf`, reads the field of one of two elements: neither test
// is the only way to that read, so it has no such proof.

interface Entry {
  key: string;
  busy: boolean;
}

export class Pool {
  private readonly entries = new Set<Entry>();
  private readonly spare = new Set<Entry>();

  add(n: number): void {
    this.entries.add({ key: "k" + n, busy: n > 1 });
    this.spare.add({ key: "s" + n, busy: n > 2 });
  }

  get idle(): number {
    let idle = 0;
    for (const entry of this.entries) if (!entry.busy) idle++;
    return idle;
  }

  idleOf(first: boolean): number {
    let idle = 0;
    for (const entry of this.entries)
      for (const other of this.spare) {
        const chosen = first ? entry : other;
        if (!chosen.busy) idle++;
      }
    return idle;
  }
}

export function read(n: number): number {
  const pool = new Pool();
  pool.add(n);
  return pool.idle * 10 + pool.idleOf(n > 0);
}
