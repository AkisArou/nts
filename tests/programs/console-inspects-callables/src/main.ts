class Point {}
class ColoredPoint extends Point {}
class Counter { static count = 3; }

function named(): number { return 1; }
async function later(): Promise<number> { return 1; }
function* values(): Generator<number> { yield 1; }
async function* asyncValues(): AsyncGenerator<number> { yield 1; }
function immediate(): Promise<number> { return Promise.resolve(1); }

function show(f: () => unknown): void { console.log(f); }

function getLater(): typeof later { return later; }

function bindResult(f: () => Promise<number>): () => Promise<number> {
  return f.bind(null);
}

export function callables(n: number): number {
  const arrow = () => n;
  console.log(named, arrow, Point);
  console.log({ f: n > 0 ? named : arrow });
  return n;
}

export function callablesControl(n: number): number {
  console.log("[Function: named] [Function: arrow] [class Point]");
  console.log(n > 0 ? "{ f: [Function: named] }" : "{ f: [Function: arrow] }");
  return n;
}

export function callableKinds(n: number): number {
  show(later);
  const record: { f: () => unknown } = { f: later };
  console.log(record);
  const list: (() => unknown)[] = [named, later, values];
  console.log(list);
  console.log(getLater());
  return n;
}

export function callableKindsControl(n: number): number {
  console.log("[AsyncFunction: later]");
  console.log("{ f: [AsyncFunction: later] }");
  console.log("[\n  [Function: named],\n  [AsyncFunction: later],\n  [GeneratorFunction: values]\n]");
  console.log("[AsyncFunction: later]");
  return n;
}

export function boundCallables(n: number): number {
  const boundLater = later.bind(null);
  console.log(boundLater);
  console.log(values.bind(null));
  console.log(asyncValues.bind(null));
  show(boundLater);
  const record: { f: () => unknown } = { f: boundLater };
  console.log(record);
  console.log(boundLater.bind(null));
  show(bindResult(n > 0 ? later : immediate));
  console.log(named.bind(null));
  return n;
}

export function boundCallablesControl(n: number): number {
  console.log("[Function: bound later] AsyncFunction");
  console.log("[Function: bound values] GeneratorFunction");
  console.log("[Function: bound asyncValues] AsyncGeneratorFunction");
  console.log("[Function: bound later] AsyncFunction");
  console.log("{ f: [Function: bound later] AsyncFunction }");
  console.log("[Function: bound bound later] AsyncFunction");
  console.log(n > 0 ? "[Function: bound later] AsyncFunction" : "[Function: bound immediate]");
  console.log("[Function: bound named]");
  return n;
}

export function constructors(n: number): number {
  console.log(ColoredPoint);
  Counter.count = n > 0 ? 4 : -4;
  console.log(Counter);
  console.log("%O", Counter);
  return n;
}

export function constructorsControl(n: number): number {
  console.log("[class ColoredPoint extends Point]");
  const expected = n > 0 ? "[class Counter] { count: 4 }" : "[class Counter] { count: -4 }";
  console.log(expected);
  console.log(expected);
  return n;
}
