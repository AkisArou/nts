class Lru<K, V> {
  private m = new Map<K, V>();
  private capacity: number;

  constructor(capacity: number) {
    this.capacity = capacity;
  }

  get(key: K): V | undefined {
    if (!this.m.has(key)) return undefined;
    const value = this.m.get(key)!;
    this.m.delete(key);
    this.m.set(key, value);
    return value;
  }

  set(key: K, value: V): void {
    this.m.delete(key);
    this.m.set(key, value);
    if (this.m.size > this.capacity) this.m.delete(this.m.keys().next().value!);
  }

  has(key: K): boolean {
    return this.m.has(key);
  }
}

function nullableCache(first: string | null): string {
  const cache = new Lru<string, string | null>(2);
  cache.set("a", first);
  cache.set("b", "B");
  cache.get("a");
  cache.set("c", "C");
  return (cache.get("a") === first) + " " + (cache.get("b") === undefined) + " " + cache.get("c");
}

export function storedNull(): string {
  return nullableCache(null);
}

export function presentInNullableCache(): string {
  return nullableCache("A");
}

export function storedUndefined(): string {
  const cache = new Lru<number, number | undefined>(2);
  cache.set(1, undefined);
  cache.set(2, 20);
  cache.get(1);
  cache.set(3, 30);
  return cache.has(1) + " " + (cache.get(1) === undefined) + " " + cache.has(2) + " " + cache.get(3);
}

class Item {
  readonly label: string;
  constructor(label: string) { this.label = label; }
}

export function storedObject(): string {
  const cache = new Lru<string, Item>(2);
  const first = new Item("A");
  cache.set("a", first);
  cache.set("b", new Item("B"));
  cache.get("a");
  cache.set("c", new Item("C"));
  return (cache.get("a") === first) + " " + cache.has("b") + " " + cache.get("c")?.label;
}

export function storedString(): string {
  const cache = new Lru<string, string>(2);
  cache.set("a", "A");
  cache.set("b", "B");
  cache.get("a");
  cache.set("c", "C");
  return cache.get("a") + " " + cache.has("b") + " " + cache.get("c");
}

export function firstKey(): string {
  const map = new Map<string | null, number>();
  const empty = map.keys().next().value === undefined;
  map.set("deleted", 1);
  map.set(null, 2);
  map.set("last", 3);
  map.delete("deleted");
  return empty + " " + (map.keys().next().value === null);
}
