let count = 10;
let unrelated = 11;
interface Data {
  active: boolean;
  callback: (this: Data | void) => void;
}
function callback(this: Data | void): void {
  if (this !== undefined) {
    Object.defineProperty(this, "active", { get() { count = 7; return true; } });
  }
}
class Loud {
  get active(): boolean { count = 7; return true; }
  callback(): void {}
}
class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #item: Data | null = null;

  #inspect(this: Owner, initial: Owner | Data = this, input: Data, ignored: Data): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }
    if (input.active) this.#value--;
  }

  run(): void {
    const item: Data = {
      active: true,
      callback,
    };
    this.#item = item;
    const initial: Data = { active: true, callback };
    this.#inspect(initial, new Loud(), item);
    item.active = true;
  }

  invoke(): void {
    const item = this.#item;
    if (item !== null) {
      const callback = item.callback; callback();
    }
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
