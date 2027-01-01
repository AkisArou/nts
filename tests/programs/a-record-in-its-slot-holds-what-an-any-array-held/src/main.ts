// **What an `any[]` held is read as itself on its way through a record slot.**
//
// An array of records whose fields are all numbers and booleans can keep the
// fields in its slots, with no object for any of them. Here such an array is
// filled out of an `any[]` read as one kind (#1961): the read out of the erased
// value is where the kind is settled, so a record gets a plain number or
// boolean, and the array of records is never what an erased value holds.
//
//   copied     the elements of an `any[]`, kept in record slots
//   bagged     the same where the `any[]`s are kept in fields and so checked
//   fields     fields of the objects an `any[]` holds
//   replaced   a slot written again from another `any[]`
//   kept       the array of records itself read back out of an `unknown`
//   controls   a record that also names a string, which has to be an object
class Mark {
  x: number;
  on: boolean;
  constructor(x: number, on: boolean) {
    this.x = x;
    this.on = on;
  }
}

class NamedMark {
  x: number;
  on: boolean;
  name: string;
  constructor(x: number, on: boolean, name: string) {
    this.x = x;
    this.on = on;
    this.name = name;
  }
}

function numbers(n: number): unknown {
  const made: any[] = [];
  for (let i = 0; i < (n & 7) + 1; i++) made.push(i * 1.5);
  return made;
}

function flags(n: number): unknown {
  const made: any[] = [];
  for (let i = 0; i < (n & 7) + 1; i++) made.push((i & 1) === 0);
  return made;
}

export function copied(n: number): number {
  const values = numbers(n) as number[];
  const ons = flags(n) as boolean[];
  const marks: Mark[] = [];
  for (let i = 0; i < values.length; i++) marks.push(new Mark(values[i]!, ons[i]!));
  let sum = 0;
  for (const mark of marks) sum += mark.on ? mark.x : -1;
  return sum;
}

export function copiedControl(n: number): number {
  const values = numbers(n) as number[];
  const ons = flags(n) as boolean[];
  const marks: NamedMark[] = [];
  for (let i = 0; i < values.length; i++) marks.push(new NamedMark(values[i]!, ons[i]!, `p${i}`));
  let sum = 0;
  for (const mark of marks) sum += mark.on ? mark.x : -mark.name.length / 2;
  return sum;
}

class Bag {
  values: any = [];
  ons: any = [];
}

function bag(n: number): Bag {
  const made = new Bag();
  for (let i = 0; i < (n & 7) + 1; i++) {
    (made.values as number[]).push(i + 0.5);
    (made.ons as boolean[]).push((i & 1) === 1);
  }
  return made;
}

export function bagged(n: number): number {
  const from = bag(n);
  const values = from.values as number[];
  const ons = from.ons as boolean[];
  const marks: Mark[] = [];
  for (let i = 0; i < values.length; i++) marks.push(new Mark(values[i]!, ons[i]!));
  let sum = 0;
  for (const mark of marks) sum += mark.on ? mark.x : -1;
  return sum;
}

export function baggedControl(n: number): number {
  const from = bag(n);
  const values = from.values as number[];
  const ons = from.ons as boolean[];
  const marks: NamedMark[] = [];
  for (let i = 0; i < values.length; i++) marks.push(new NamedMark(values[i]!, ons[i]!, "ab"));
  let sum = 0;
  for (const mark of marks) sum += mark.on ? mark.x : -mark.name.length / 2;
  return sum;
}

function objects(n: number): unknown {
  const made: any[] = [];
  for (let i = 0; i < (n & 3) + 1; i++) made.push(new NamedMark(i, (n & 1) === 0, "p"));
  return made;
}

export function fields(n: number): number {
  const from = objects(n) as NamedMark[];
  const marks: Mark[] = [];
  for (let i = 0; i < from.length; i++) marks.push(new Mark(from[i]!.x, from[i]!.on));
  let sum = 0;
  for (const mark of marks) sum = sum * 3 + (mark.on ? mark.x : 1);
  return sum;
}

export function replaced(n: number): number {
  const values = numbers(n) as number[];
  const marks: Mark[] = [];
  for (let i = 0; i < 4; i++) marks.push(new Mark(i, true));
  for (let i = 0; i < 4; i++) marks[i] = new Mark(values[i % values.length]! + 1, false);
  let sum = 0;
  for (const mark of marks) sum = sum * 2 + (mark.on ? 100 : mark.x);
  return sum;
}

function sumOf(value: unknown): number {
  let sum = 0;
  for (const mark of value as Mark[]) sum += mark.on ? mark.x : 1;
  return sum;
}

export function kept(n: number): number {
  const values = numbers(n) as number[];
  const marks: Mark[] = [];
  for (let i = 0; i < values.length; i++) marks.push(new Mark(values[i]!, i > 1));
  const first = marks[0]!.x;
  return sumOf(marks) + first;
}
