// **An empty array kept as `any` is of no kind until something is put in it.**
//
// `items: any = []` is written once and says nothing of what goes in it. Every
// `any` a field, a `Map` or a dictionary keeps is one place to the compiler, so
// where one is filled as a `string[]` and another as a `number[]`, no one kind is
// right for both, and each read stopped by name as an array of tagged values
// (#1961). An empty array is no kind either: what is first written in it gives it
// one.
//
//   field, cache, records   filled and read through one cast, from a parameter
//                           whose type is all that says it is there
//   apart, fields           two kinds, kept in one dictionary and one class
//   absent                  a `null` and an `undefined` stored, asked again
//                           through no name of a kind
//   named                   an `any[]` field, beside one filled under that name
//   controls                the same through arrays typed where they are made
//
// One first filled as a `number[]` is of another class on the JVM, which stops by
// name: tests/outcomes/an-empty-array-first-filled-with-numbers-on-the-jvm.
interface Point {
  x: number;
}

class Bag {
  items: any = [];
  points: any = [];
}

class TypedBag {
  items: any = [] as string[];
  points: any = [] as Point[];
}

function add(bag: Bag, text: string): void {
  (bag.items as string[]).push(text);
}

export function field(n: number): string {
  const bag = new Bag();
  for (let i = 0; i < n && i < 4; i++) add(bag, `t${i}`);
  return `${(bag.items as string[]).join("+")} ${(bag.items as string[]).length}`;
}

export function fieldControl(n: number): string {
  const bag = new TypedBag();
  for (let i = 0; i < n && i < 4; i++) (bag.items as string[]).push(`t${i}`);
  return `${(bag.items as string[]).join("+")} ${(bag.items as string[]).length}`;
}

export function fields(n: number): string {
  const bag = new Bag();
  add(bag, "q");
  (bag.points as Point[]).push({ x: n });
  return `${(bag.items as string[])[0]} ${(bag.points as Point[])[0]!.x + 1}`;
}

export function fieldsControl(n: number): string {
  const bag = new TypedBag();
  (bag.items as string[]).push("q");
  (bag.points as Point[]).push({ x: n });
  return `${(bag.items as string[])[0]} ${(bag.points as Point[])[0]!.x + 1}`;
}

export function cache(n: number): string {
  const lists = new Map<string, any>();
  const put = (key: string, text: string): void => {
    if (!lists.has(key)) lists.set(key, []);
    (lists.get(key) as string[]).push(text);
  };
  put("x", "one");
  put("x", `two${n}`);
  put("y", "three");
  return `${(lists.get("x") as string[]).join("+")} ${(lists.get("y") as string[]).length}`;
}

export function records(n: number): number {
  const bag = new Bag();
  const put = (point: Point): void => {
    (bag.items as Point[]).push(point);
  };
  put({ x: n });
  put({ x: 2 });
  let sum = 0;
  for (const point of bag.items as Point[]) sum += point.x;
  return sum;
}

export function apart(n: number): string {
  const kept: Record<string, any> = {};
  kept["a"] = [];
  (kept["a"] as string[]).push("q");
  kept["b"] = [n, 2];
  kept["c"] = [];
  return `${(kept["a"] as string[])[0]} ${(kept["b"] as number[])[0]! + 1} ${(kept["c"] as string[]).length}`;
}

export function apartControl(n: number): string {
  const kept: Record<string, any> = {};
  kept["a"] = [] as string[];
  (kept["a"] as string[]).push("q");
  kept["b"] = [n, 2] as number[];
  kept["c"] = [] as string[];
  return `${(kept["a"] as string[])[0]} ${(kept["b"] as number[])[0]! + 1} ${(kept["c"] as string[]).length}`;
}

function shown(value: unknown, at: number): string {
  return Array.isArray(value) ? `${typeof value[at]} ${String(value[at])}` : "no array";
}

export function absent(n: number): string {
  const bag = new Bag();
  const other = new Bag();
  const none = (text: string | null): void => {
    (bag.items as (string | null)[]).push(text);
  };
  const missing = (text: string | undefined): void => {
    (other.items as (string | undefined)[]).push(text);
  };
  none(null);
  none(`n${n}`);
  missing(undefined);
  missing(`n${n}`);
  (bag.points as Point[]).push({ x: n });
  return `${shown(bag.items, 0)} ${shown(bag.items, 1)} ${shown(other.items, 0)} ${shown(other.items, 1)} ${
    shown(bag.points, 0)
  } ${JSON.stringify(bag.items)}`;
}

class Named {
  items: any[] = [];
}

export function named(n: number): string {
  const cast = new Named();
  const own = new Named();
  const kept: any = cast.items;
  const put = (text: string): void => {
    (kept as string[]).push(text);
  };
  put("a");
  put(`b${n}`);
  own.items.push(n);
  own.items.push("two");
  return `${(kept as string[]).join("+")} ${cast.items.length} ${own.items.length} ${String(own.items[0])} ${
    String(own.items[1])
  }`;
}
