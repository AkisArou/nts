class Box {
  value: number;
  constructor(value: number) { this.value = value; }
}

function arrayCase(): string {
  let x: number[];
  const f = (): string => { if (x === undefined) { x = [1, 2]; return "set"; } return String(x.length); };
  const t = (): string => typeof x;
  const before = t();
  return before + " " + f() + " " + f();
}

function booleanCase(): string {
  var x: boolean;
  const f = (): string => { if (x === undefined) { x = true; return "set"; } return String(x); };
  const t = (): string => typeof x;
  const before = t();
  return before + " " + f() + " " + f();
}

function functionCase(): string {
  let x: () => number;
  const f = (): string => { if (x === undefined) { x = () => 5; return "set"; } return String(x()); };
  const t = (): string => typeof x;
  const before = t();
  return before + " " + f() + " " + f();
}

function mapCase(): string {
  let x: Map<string, number>;
  const f = (): string => { if (x === undefined) { x = new Map([["a", 1]]); return "set"; } return String(x.size); };
  const t = (): string => typeof x;
  const before = t();
  return before + " " + f() + " " + f();
}

function nullableCase(): string {
  let x: Box | null;
  const f = (): string => { if (x === undefined) { x = new Box(8); return "set"; } return String(x === null ? "null" : x.value); };
  const t = (): string => typeof x;
  const before = t();
  return before + " " + f() + " " + f();
}

function numberCase(): string {
  let x: number;
  const f = (): string => { if (x === undefined) { x = 3; return "set"; } return String(x); };
  const t = (): string => typeof x;
  const before = t();
  return before + " " + f() + " " + f();
}

function objectCase(): string {
  let x: Box;
  const f = (): string => { if (x === undefined) { x = new Box(7); return "set"; } return String(x.value); };
  const t = (): string => typeof x;
  const before = t();
  return before + " " + f() + " " + f();
}

function stringCase(): string {
  let x: string;
  const f = (): string => { if (x === undefined) { x = "s"; return "set"; } return x; };
  const t = (): string => typeof x;
  const before = t();
  return before + " " + f() + " " + f();
}

function storeFirst(): number | undefined {
  let total: number;
  const read = (): number | undefined => total;
  total = 7;
  const seen = read();
  return seen;
}

function beforeStore(): number | undefined {
  let total: number;
  const read = (): number | undefined => total;
  const seen = read();
  total = 7;
  return seen;
}

function genericBeforeAndAfter<T>(sample: T): string {
  let pending!: T;
  const missing = (): boolean => pending === undefined;
  const before = missing();
  pending = sample;
  return String(before) + "," + String(missing());
}

function genericUnwritten<T>(_sample: T): boolean {
  let pending!: T;
  const missing = (): boolean => pending === undefined;
  return missing();
}

console.log("out",
  arrayCase(),
  arrayCase(),
  booleanCase(),
  booleanCase(),
  functionCase(),
  functionCase(),
  mapCase(),
  mapCase(),
  nullableCase(),
  nullableCase(),
  numberCase(),
  numberCase(),
  objectCase(),
  objectCase(),
  stringCase(),
  stringCase(),
  beforeStore(),
  storeFirst(),
  genericBeforeAndAfter<boolean>(false),
  genericBeforeAndAfter<{ id: number }>({ id: 9 }),
  genericBeforeAndAfter<string>("stored"),
  genericBeforeAndAfter<string | null>(null),
  genericUnwritten<boolean>(false),
  genericUnwritten<{ id: number }>({ id: 9 })
);
