// **An `any[]` written past its end keeps the gap, whoever reads it.**
//
// `out[2] = "k"` on an empty array leaves two slots unwritten, and only a tagged
// slot can say it is missing. An `any[]` whose one reader wants a `string[]` was
// built as one, so the store stopped by name before any reader ran (#1961). Now
// an array a store may leave a gap in stays an `any[]`.
//
//   backwards   filled from its end, for a reader that asks its length
//   numbers     the same, summed
//   sparse      one element, and the slots before it
//   skipped     a loop that leaves one out
//   unread      the reader that would name the kind never runs
//   again       a loop that makes the array anew part of the way
//   controls    the reader wants an `unknown[]`; and arrays filled in order, by
//               a count that not every time round steps, or made whole, which
//               are built as their reader's kind
function count(value: unknown): number {
  return (value as string[]).length;
}

function countControl(value: unknown): number {
  return (value as unknown[]).length;
}

function total(value: unknown): number {
  let sum = 0;
  for (const x of value as number[]) sum += x;
  return sum;
}

function backwardsFrom(n: number): any[] {
  const out: any[] = [];
  for (let i = n - 1; i >= 0; i--) out[i] = `k${i}`;
  return out;
}

export function backwards(n: number): string {
  const made = backwardsFrom((n & 3) + 2);
  return `${count(made)} ${String(made[0])} ${String(made[1])}`;
}

export function backwardsControl(n: number): string {
  const made = backwardsFrom((n & 3) + 2);
  return `${countControl(made)} ${String(made[0])} ${String(made[1])}`;
}

export function numbers(n: number): number {
  const out: any[] = [];
  for (let i = (n & 3) + 1; i >= 0; i--) out[i] = i + 0.5;
  return total(out);
}

function lengthOf(value: any): number {
  return (value as number[]).length;
}

export function sparse(n: number): string {
  const out: any[] = [];
  out[3] = n;
  return `${lengthOf(out)} ${out[0] === undefined} ${typeof out[3]} ${JSON.stringify(out)}`;
}

export function skipped(n: number): string {
  const out: any[] = [];
  for (let i = 0; i < 4; i++) if (i !== (n & 3)) out[i] = `k${i}`;
  return `${count(out)} ${String(out[0])} ${String(out[1])} ${String(out[2])}`;
}

function show(value: any, all: boolean): string {
  if (all) return (value as string[]).join();
  return `length ${(value as any[]).length}`;
}

export function unread(n: number): string {
  const out: any[] = [];
  out[2] = `c${n}`;
  out[0] = "a";
  out[1] = "b";
  return show(out, n === 123456);
}

export function again(n: number): string {
  let out: any[] = [];
  for (let i = 0; i < 4; i++) {
    out[i] = `k${i}`;
    if (i === (n & 1)) out = [];
  }
  return `${count(out)} ${String(out[0])} ${String(out[3])}`;
}

function name(i: number): string {
  return `k${i}`;
}

function joined(value: any): string {
  return (value as string[]).join("+");
}

export function inOrderControl(n: number): string {
  const out: any[] = [];
  for (let i = 0; i < (n & 3) + 1; i++) out[i] = name(i);
  const kept: any[] = [];
  let count = 0;
  for (let i = 0; i < 6; i++) if (i !== (n & 3)) kept[count++] = name(i);
  const whole: any[] = ["a", name(n)];
  return `${joined(out)} ${joined(kept)} ${joined(whole)}`;
}
