// The keys of a type with an optional property, which its literals write first,
// write last, or leave out. The layout takes the order the literals agree on,
// and `Object.keys`, `JSON.stringify` and `for...in` read it.
//
// The control is a type with no optional property.

interface Whole {
  host: string;
  title: string;
}

interface First {
  size?: number;
  path: string;
  mode: string;
  flag: boolean;
}

interface Last {
  width?: number;
  kind: string;
  label: string;
}

interface Without {
  depth?: number;
  tone: string;
  shade: string;
}

export function control(n: number): string {
  const whole: Whole = { title: `t${n}`, host: "h" };
  let walked = "";
  for (const key in whole) walked += `${key} `;
  return `${Object.keys(whole).join()} ${JSON.stringify(whole)} ${walked}`;
}

export function writtenFirst(n: number): string {
  const all: First = { size: n, flag: true, mode: "r", path: "p" };
  const some: First = { flag: false, mode: "w", path: "q" };
  let walked = "";
  for (const key in all) walked += `${key} `;
  for (const key in some) walked += `${key} `;
  return `${Object.keys(all).join()} ${Object.keys(some).join()} ${JSON.stringify(all)} ${JSON.stringify(some)} ${walked}`;
}

export function writtenLast(n: number): string {
  const all: Last = { label: "l", kind: "k", width: n };
  const some: Last = { label: "m", kind: "j" };
  let walked = "";
  for (const key in all) walked += `${key} `;
  for (const key in some) walked += `${key} `;
  return `${Object.keys(all).join()} ${Object.keys(some).join()} ${JSON.stringify(all)} ${JSON.stringify(some)} ${walked}`;
}

export function leftOut(n: number): string {
  const some: Without = { shade: `s${n}`, tone: "t" };
  let walked = "";
  for (const key in some) walked += `${key} `;
  return `${Object.keys(some).join()} ${JSON.stringify(some)} ${walked}`;
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(writtenFirst(n));
  console.log(writtenLast(n));
  console.log(leftOut(n));
}
