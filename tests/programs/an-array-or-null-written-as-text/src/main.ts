// `String(xs)`, a template and `+ ""` of an array, a class's instance or an
// object literal call what its type prints by. A `string[] | null` was sent
// there too, with no test of whether it was null: `String(null)` read the length
// of an array at address zero. In a generic, `x && "and"` is typed `"and"`
// alone, so the null it keeps of a null `x` was read as a string.
//
// The controls are the same conversions of values that are never absent, which
// still go straight there.

class Point {
  readonly at: number;
  constructor(at: number) {
    this.at = at;
  }
  toString(): string {
    return "P" + this.at;
  }
}

class Plain {
  readonly at: number;
  constructor(at: number) {
    this.at = at;
  }
}

function words(n: number): string[] {
  return n > 2 ? ["a" + n, "b"] : [];
}

function wordsOrNull(n: number): string[] | null {
  return n % 2 === 0 ? null : words(n);
}

function numbersOrUndefined(n: number): number[] | undefined {
  return n % 2 === 0 ? undefined : [n, n / 2];
}

function pointOrNull(n: number): Point | null {
  return n % 2 === 0 ? null : new Point(n);
}

function plainOrUndefined(n: number): Plain | undefined {
  return n % 2 === 0 ? undefined : new Plain(n);
}

class Amount {
  readonly at: number;
  constructor(at: number) {
    this.at = at;
  }
  valueOf(): number {
    return this.at;
  }
}

type Box = { k: number };

function amountOrNull(n: number): Amount | null {
  return n % 2 === 0 ? null : new Amount(n);
}

function boxOrNull(n: number): Box | null {
  return n % 2 === 0 ? null : { k: n };
}

function boxOrUndefined(n: number): Box | undefined {
  return n % 2 === 0 ? undefined : { k: n };
}

function textOrNull(n: number): string | null {
  return n % 2 === 0 ? null : "t" + n;
}

function textOrUndefined(n: number): string | undefined {
  return n % 2 === 0 ? undefined : "t" + n;
}

function errorOrNull(n: number): Error | null {
  return n % 2 === 0 ? null : new RangeError("r" + n);
}

export function strings(n: number): string {
  const xs = wordsOrNull(n);
  return String(xs) + "|" + `<${xs}>` + "|" + (xs + "") + "|" + [xs, xs].join("-");
}

export function numbers(n: number): string {
  const xs = numbersOrUndefined(n);
  return String(xs) + "|" + `<${xs}>` + "|" + (xs + "") + "|" + [xs, xs].join("-");
}

export function instances(n: number): string {
  const point = pointOrNull(n);
  const plain = plainOrUndefined(n);
  const error = errorOrNull(n);
  return `${String(point)} <${point}> ${String(plain)} <${plain}> ${String(error)} <${error}>`;
}

export function added(n: number): string {
  const point = pointOrNull(n);
  const plain = plainOrUndefined(n);
  const amount = amountOrNull(n);
  let text = "" + point + "|" + (plain + "") + "|" + amount + "|" + `${amount}` + String(amount);
  text += pointOrNull(n + 1);
  return text;
}

export function literals(n: number): string {
  const box = boxOrNull(n);
  const other = boxOrUndefined(n);
  return `${String(box)} <${box}> ${"" + box} ${String(other)} <${other}> ${other + ""}`;
}

function anyText<T>(x: T): string {
  return String(x) + "|" + `<${x}>`;
}

function arrayText<T>(xs: T[] | null | undefined): string {
  return String(xs) + "|" + `<${xs}>` + "|" + (xs + "");
}

export function generics(n: number): string {
  return [
    anyText(pointOrNull(n)),
    anyText(plainOrUndefined(n)),
    anyText(boxOrNull(n)),
    anyText(wordsOrNull(n)),
    anyText(numbersOrUndefined(n)),
    arrayText(wordsOrNull(n)),
    arrayText(numbersOrUndefined(n)),
  ].join(" ");
}

function kept<T>(x: T): string {
  const held = x && "and";
  return `${x && "and"}` + "|" + String(x && "and") + "|" + ("" + (x && "and")) + "|" + `${held}`;
}

/** What `&&` keeps of a null or undefined operand is that operand. */
export function keptByAnd(n: number): string {
  return kept(textOrNull(n)) + " " + kept(textOrUndefined(n));
}

/** Control: `&&` over a string that is never absent. */
export function controlAnd(n: number): string {
  return kept("t" + n) + " " + kept(n % 2 === 0 ? "" : "x");
}

/** The test already made leaves nothing absent. */
export function tested(n: number): string {
  const xs = wordsOrNull(n);
  return xs === null ? "none" : String(xs) + `<${xs}>`;
}

/** Control: a value that is never absent. */
export function controlPresent(n: number): string {
  const xs = words(n);
  const point = new Point(n);
  const amount = new Amount(n);
  const box: Box = { k: n };
  const objects = `${String(point)} <${point}> ${"" + point} ${"" + amount} ${String(box)} <${box}>`;
  return `${String(xs)} <${xs}> ${xs + ""} ${objects} ${String([n, 1])} ${anyText(xs)} ${anyText(point)}`;
}
