interface Link {
  label: string;
  next?: Link;
}

export function records(n: number): number {
  const value = { 10: "ten", 2: "two", a: n & 7, b: [1, 2], "a b": "it\'s" };
  console.log(value);
  return n;
}

export function recordsControl(n: number): number {
  console.log(`{ '2': 'two', '10': 'ten', a: ${n & 7}, b: [ 1, 2 ], 'a b': "it's" }`);
  return n;
}

export function nesting(n: number): number {
  console.log({});
  console.log([]);
  const leaf = { n };
  const branch = { data: leaf };
  const nested = { next: branch };
  console.log({ nested });
  console.log([{ a: "012345678901234567890123456789012345", b: "abcdefghijklmno" }, { a: "two", b: "three" }]);
  return n;
}

export function nestingControl(n: number): number {
  console.log("{}");
  console.log("[]");
  console.log("{ nested: { next: { data: [Object] } } }");
  console.log("[\n  { a: '012345678901234567890123456789012345', b: 'abcdefghijklmno' },\n  { a: 'two', b: 'three' }\n]");
  return n;
}

export function circular(n: number): number {
  const self: Link = { label: "self" };
  self.next = self;
  console.log(self);
  const shared: Link = { label: "shared" };
  console.log({ a: shared, b: shared });
  return n;
}

export function circularControl(n: number): number {
  console.log("<ref *1> { label: 'self', next: [Circular *1] }");
  console.log("{ a: { label: 'shared' }, b: { label: 'shared' } }");
  return n;
}

export function arrays(n: number): number {
  const values: number[] = [];
  for (let index = 0; index < 103; index++) values.push(index);
  console.log(values);
  console.log([1, , 2, undefined, , 3]);
  return n;
}

export function arraysControl(n: number): number {
  let text = "[\n";
  for (let index = 0; index < 100; index++) {
    if (index % 12 === 0) text += "  ";
    text += String(index).padStart(2, " ") + ",";
    text += index % 12 === 11 || index === 99 ? "\n" : " ";
  }
  console.log(text + "  ... 3 more items\n]");
  console.log("[ 1, <1 empty item>, 2, undefined, <1 empty item>, 3 ]");
  return n;
}

function mutate(value: { count: number }): number {
  value.count++;
  return value.count;
}

export function argumentsBeforeWalk(n: number): number {
  const value = { count: 0 };
  console.log(value, mutate(value));
  return n;
}

export function argumentsBeforeWalkControl(n: number): number {
  const value = { count: 0 };
  const last = mutate(value);
  console.log(`{ count: ${value.count} }`, last);
  return n;
}

export function assertedAbsence(n: number): number {
  const value = { count: 0 };
  console.log(void mutate(value) as unknown as { count: number });
  console.log(null as unknown as { count: number });
  const maybe = n & 1 ? value : undefined;
  console.log(maybe as { count: number });
  console.log(value.count);
  return n;
}

export function assertedAbsenceControl(n: number): number {
  const value = { count: 0 };
  mutate(value);
  console.log("undefined");
  console.log("null");
  console.log(n & 1 ? "{ count: 1 }" : "undefined");
  console.log(value.count);
  return n;
}
