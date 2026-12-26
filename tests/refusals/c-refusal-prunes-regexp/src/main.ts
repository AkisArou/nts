// expect: emit-c --napi -> NTS2006 no declaration for `Store#save` to take a signature from

interface Store {
  save(s: string): void;
}
class Mem implements Store {
  save(s: string): void {
    Date.now();
  }
}
export function f(store: Store, s: string): boolean {
  store.save(s);
  return /^#a$/.test(s);
}

// A callable export for the corpus to compare in both projects.
export function surviving(s: string): boolean { return /^#b$/.test(s); }
