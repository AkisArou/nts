// `n | 0`, `n >>> 0` and `~~n` drop a fraction and the sign of a zero, and wrap
// past 32 bits. Each place that reads the result reads the narrowed number: an
// element, a field, an argument, a result, a capture, a yielded value, a comparison,
// a text and a key. On the JVM a field and what flows through it are held as a double where
// that saves a conversion, and `n | 0` of an `n` proved in range gave `7.5`.
//
// Each operator is asked of numbers in its range and of numbers past it, by
// functions of their own: a range is proved from every caller of a function.

function half(x: number): number {
  return x / 2;
}

class OrSmallHeld {
  k: number;
  last = 0;
  constructor(k: number) {
    this.k = k;
  }
}

function orSmallOf(n: number): number {
  return n | 0;
}

function* orSmallYields(n: number): Generator<number> {
  yield n | 0;
}

function orSmallMaybe(n: number | undefined): number {
  const got = n === undefined ? undefined : n | 0;
  return got === undefined ? 0.5 : got / 2;
}

function orSmallSites(n: number): string {
  const pushed: number[] = [];
  pushed.push(n | 0);
  const stored = [0.5, 0.5];
  stored[1] = n | 0;
  const held = new OrSmallHeld(n | 0);
  held.last = n | 0;
  const kept = n | 0;
  let moved = 0.25;
  const move = (): number => (moved = n | 0);
  const times = (by: number): number => kept * by;
  const boxed: unknown = n | 0;
  const names = new Map<number, string>([[n | 0, "named"]]);
  const seen = new Set<number>([n | 0]);
  let sum = 0;
  for (let i = 0; i < 3; i++) {
    sum += n | 0;
  }
  let yielded = 0.5;
  for (const each of orSmallYields(n)) {
    yielded += each / 2;
  }
  const wrapped = held.last;
  for (let i = 0; i < 4; i++) {
    held.last = (held.last + kept) | 0;
  }
  return [
    pushed[0], stored[1], held.k, wrapped, held.last / 2, half(n | 0), orSmallOf(n) / 2, times(0.5), move(), moved,
    `${n | 0}`, String(boxed), names.has(n), [...names.keys()][0], seen.has(n), [...seen][0],
    (n | 0) === half(n) * 2, (n | 0) < n + 0.25, (n | 0) > n - 0.25, 1 / (n | 0), 1 / held.k, 1 / ((n | 0) * -3), sum / 2, yielded, orSmallMaybe(n), orSmallMaybe(undefined), n > 0 ? n | 0 : 0.5,
  ].join(" ");
}

class ShiftSmallHeld {
  k: number;
  last = 0;
  constructor(k: number) {
    this.k = k;
  }
}

function shiftSmallOf(n: number): number {
  return n >>> 0;
}

function* shiftSmallYields(n: number): Generator<number> {
  yield n >>> 0;
}

function shiftSmallMaybe(n: number | undefined): number {
  const got = n === undefined ? undefined : n >>> 0;
  return got === undefined ? 0.5 : got / 2;
}

function shiftSmallSites(n: number): string {
  const pushed: number[] = [];
  pushed.push(n >>> 0);
  const stored = [0.5, 0.5];
  stored[1] = n >>> 0;
  const held = new ShiftSmallHeld(n >>> 0);
  held.last = n >>> 0;
  const kept = n >>> 0;
  let moved = 0.25;
  const move = (): number => (moved = n >>> 0);
  const times = (by: number): number => kept * by;
  const boxed: unknown = n >>> 0;
  const names = new Map<number, string>([[n >>> 0, "named"]]);
  const seen = new Set<number>([n >>> 0]);
  let sum = 0;
  for (let i = 0; i < 3; i++) {
    sum += n >>> 0;
  }
  let yielded = 0.5;
  for (const each of shiftSmallYields(n)) {
    yielded += each / 2;
  }
  const wrapped = held.last;
  for (let i = 0; i < 4; i++) {
    held.last = (held.last + kept) >>> 0;
  }
  return [
    pushed[0], stored[1], held.k, wrapped, held.last / 2, half(n >>> 0), shiftSmallOf(n) / 2, times(0.5), move(), moved,
    `${n >>> 0}`, String(boxed), names.has(n), [...names.keys()][0], seen.has(n), [...seen][0],
    (n >>> 0) === half(n) * 2, (n >>> 0) < n + 0.25, (n >>> 0) > n - 0.25, 1 / (n >>> 0), 1 / held.k, 1 / ((n >>> 0) * -3), sum / 2, yielded, shiftSmallMaybe(n), shiftSmallMaybe(undefined), n > 0 ? n >>> 0 : 0.5,
  ].join(" ");
}

class TildeSmallHeld {
  k: number;
  last = 0;
  constructor(k: number) {
    this.k = k;
  }
}

function tildeSmallOf(n: number): number {
  return ~~n;
}

function* tildeSmallYields(n: number): Generator<number> {
  yield ~~n;
}

function tildeSmallMaybe(n: number | undefined): number {
  const got = n === undefined ? undefined : ~~n;
  return got === undefined ? 0.5 : got / 2;
}

function tildeSmallSites(n: number): string {
  const pushed: number[] = [];
  pushed.push(~~n);
  const stored = [0.5, 0.5];
  stored[1] = ~~n;
  const held = new TildeSmallHeld(~~n);
  held.last = ~~n;
  const kept = ~~n;
  let moved = 0.25;
  const move = (): number => (moved = ~~n);
  const times = (by: number): number => kept * by;
  const boxed: unknown = ~~n;
  const names = new Map<number, string>([[~~n, "named"]]);
  const seen = new Set<number>([~~n]);
  let sum = 0;
  for (let i = 0; i < 3; i++) {
    sum += ~~n;
  }
  let yielded = 0.5;
  for (const each of tildeSmallYields(n)) {
    yielded += each / 2;
  }
  const wrapped = held.last;
  for (let i = 0; i < 4; i++) {
    held.last = ~~(held.last + kept);
  }
  return [
    pushed[0], stored[1], held.k, wrapped, held.last / 2, half(~~n), tildeSmallOf(n) / 2, times(0.5), move(), moved,
    `${~~n}`, String(boxed), names.has(n), [...names.keys()][0], seen.has(n), [...seen][0],
    (~~n) === half(n) * 2, (~~n) < n + 0.25, (~~n) > n - 0.25, 1 / (~~n), 1 / held.k, 1 / ((~~n) * -3), sum / 2, yielded, tildeSmallMaybe(n), tildeSmallMaybe(undefined), n > 0 ? ~~n : 0.5,
  ].join(" ");
}

class OrLargeHeld {
  k: number;
  last = 0;
  constructor(k: number) {
    this.k = k;
  }
}

function orLargeOf(n: number): number {
  return n | 0;
}

function* orLargeYields(n: number): Generator<number> {
  yield n | 0;
}

function orLargeMaybe(n: number | undefined): number {
  const got = n === undefined ? undefined : n | 0;
  return got === undefined ? 0.5 : got / 2;
}

function orLargeSites(n: number): string {
  const pushed: number[] = [];
  pushed.push(n | 0);
  const stored = [0.5, 0.5];
  stored[1] = n | 0;
  const held = new OrLargeHeld(n | 0);
  held.last = n | 0;
  const kept = n | 0;
  let moved = 0.25;
  const move = (): number => (moved = n | 0);
  const times = (by: number): number => kept * by;
  const boxed: unknown = n | 0;
  const names = new Map<number, string>([[n | 0, "named"]]);
  const seen = new Set<number>([n | 0]);
  let sum = 0;
  for (let i = 0; i < 3; i++) {
    sum += n | 0;
  }
  let yielded = 0.5;
  for (const each of orLargeYields(n)) {
    yielded += each / 2;
  }
  const wrapped = held.last;
  for (let i = 0; i < 4; i++) {
    held.last = (held.last + kept) | 0;
  }
  return [
    pushed[0], stored[1], held.k, wrapped, held.last / 2, half(n | 0), orLargeOf(n) / 2, times(0.5), move(), moved,
    `${n | 0}`, String(boxed), names.has(n), [...names.keys()][0], seen.has(n), [...seen][0],
    (n | 0) === half(n) * 2, (n | 0) < n + 0.25, (n | 0) > n - 0.25, 1 / (n | 0), 1 / held.k, 1 / ((n | 0) * -3), sum / 2, yielded, orLargeMaybe(n), orLargeMaybe(undefined), n > 0 ? n | 0 : 0.5,
  ].join(" ");
}

class ShiftLargeHeld {
  k: number;
  last = 0;
  constructor(k: number) {
    this.k = k;
  }
}

function shiftLargeOf(n: number): number {
  return n >>> 0;
}

function* shiftLargeYields(n: number): Generator<number> {
  yield n >>> 0;
}

function shiftLargeMaybe(n: number | undefined): number {
  const got = n === undefined ? undefined : n >>> 0;
  return got === undefined ? 0.5 : got / 2;
}

function shiftLargeSites(n: number): string {
  const pushed: number[] = [];
  pushed.push(n >>> 0);
  const stored = [0.5, 0.5];
  stored[1] = n >>> 0;
  const held = new ShiftLargeHeld(n >>> 0);
  held.last = n >>> 0;
  const kept = n >>> 0;
  let moved = 0.25;
  const move = (): number => (moved = n >>> 0);
  const times = (by: number): number => kept * by;
  const boxed: unknown = n >>> 0;
  const names = new Map<number, string>([[n >>> 0, "named"]]);
  const seen = new Set<number>([n >>> 0]);
  let sum = 0;
  for (let i = 0; i < 3; i++) {
    sum += n >>> 0;
  }
  let yielded = 0.5;
  for (const each of shiftLargeYields(n)) {
    yielded += each / 2;
  }
  const wrapped = held.last;
  for (let i = 0; i < 4; i++) {
    held.last = (held.last + kept) >>> 0;
  }
  return [
    pushed[0], stored[1], held.k, wrapped, held.last / 2, half(n >>> 0), shiftLargeOf(n) / 2, times(0.5), move(), moved,
    `${n >>> 0}`, String(boxed), names.has(n), [...names.keys()][0], seen.has(n), [...seen][0],
    (n >>> 0) === half(n) * 2, (n >>> 0) < n + 0.25, (n >>> 0) > n - 0.25, 1 / (n >>> 0), 1 / held.k, 1 / ((n >>> 0) * -3), sum / 2, yielded, shiftLargeMaybe(n), shiftLargeMaybe(undefined), n > 0 ? n >>> 0 : 0.5,
  ].join(" ");
}

class TildeLargeHeld {
  k: number;
  last = 0;
  constructor(k: number) {
    this.k = k;
  }
}

function tildeLargeOf(n: number): number {
  return ~~n;
}

function* tildeLargeYields(n: number): Generator<number> {
  yield ~~n;
}

function tildeLargeMaybe(n: number | undefined): number {
  const got = n === undefined ? undefined : ~~n;
  return got === undefined ? 0.5 : got / 2;
}

function tildeLargeSites(n: number): string {
  const pushed: number[] = [];
  pushed.push(~~n);
  const stored = [0.5, 0.5];
  stored[1] = ~~n;
  const held = new TildeLargeHeld(~~n);
  held.last = ~~n;
  const kept = ~~n;
  let moved = 0.25;
  const move = (): number => (moved = ~~n);
  const times = (by: number): number => kept * by;
  const boxed: unknown = ~~n;
  const names = new Map<number, string>([[~~n, "named"]]);
  const seen = new Set<number>([~~n]);
  let sum = 0;
  for (let i = 0; i < 3; i++) {
    sum += ~~n;
  }
  let yielded = 0.5;
  for (const each of tildeLargeYields(n)) {
    yielded += each / 2;
  }
  const wrapped = held.last;
  for (let i = 0; i < 4; i++) {
    held.last = ~~(held.last + kept);
  }
  return [
    pushed[0], stored[1], held.k, wrapped, held.last / 2, half(~~n), tildeLargeOf(n) / 2, times(0.5), move(), moved,
    `${~~n}`, String(boxed), names.has(n), [...names.keys()][0], seen.has(n), [...seen][0],
    (~~n) === half(n) * 2, (~~n) < n + 0.25, (~~n) > n - 0.25, 1 / (~~n), 1 / held.k, 1 / ((~~n) * -3), sum / 2, yielded, tildeLargeMaybe(n), tildeLargeMaybe(undefined), n > 0 ? ~~n : 0.5,
  ].join(" ");
}

export function orSmall(): string {
  return [orSmallSites(7.5), orSmallSites(-7.5), orSmallSites(-0), orSmallSites(-0.5), orSmallSites(3)].join("\n");
}

export function shiftSmall(): string {
  return [shiftSmallSites(7.5), shiftSmallSites(0.5), shiftSmallSites(3)].join("\n");
}

export function tildeSmall(): string {
  return [tildeSmallSites(7.5), tildeSmallSites(-7.5), tildeSmallSites(-0), tildeSmallSites(-0.5), tildeSmallSites(3)].join("\n");
}

export function orLarge(): string {
  return [orLargeSites(2 ** 31), orLargeSites(2 ** 32 + 5), orLargeSites(-(2 ** 31) - 1.5), orLargeSites(NaN), orLargeSites(Infinity)].join("\n");
}

export function shiftLarge(): string {
  return [shiftLargeSites(2 ** 31), shiftLargeSites(2 ** 32 + 5), shiftLargeSites(-(2 ** 31) - 1.5), shiftLargeSites(NaN), shiftLargeSites(Infinity)].join("\n");
}

export function tildeLarge(): string {
  return [tildeLargeSites(2 ** 31), tildeLargeSites(2 ** 32 + 5), tildeLargeSites(-(2 ** 31) - 1.5), tildeLargeSites(NaN), tildeLargeSites(Infinity)].join("\n");
}
