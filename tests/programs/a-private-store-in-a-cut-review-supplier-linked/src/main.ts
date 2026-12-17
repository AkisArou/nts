let count = 10;
let unrelated = 11;
interface Data {
  active: boolean;
  next: Data | null;
}

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #first: Data | null = null;

  #inspect(input: Data): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }
    const next = input.next;
    if (next !== null) next.active = false;
  }

  run(): void {
    const item: Data = { active: true, next: this.#first };
    if (this.#first !== null) this.#first.next = item;
    this.#first = item;
    this.#inspect(item);
  }
}

new Owner().run();

export function readCount(): number { return count; }
export function readUnrelated(): number { return unrelated; }
export function writeBindings(n: number): number {
  count = n;
  unrelated = n + 1;
  return n;
}
