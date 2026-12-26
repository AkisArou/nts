interface Host { fail(): void; }
class Stream implements Host {
  reader: { m(): void } | null = null;
  fail(): void {}
}
let on = false;
export function callIt(host: Host): boolean {
  host.fail();
  return on;
}

// A callable export for the corpus to compare in both projects.
export function surviving(b: boolean): boolean { return !b; }
