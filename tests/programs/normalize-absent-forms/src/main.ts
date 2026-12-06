// `normalize` resolves an absent form before converting it, whatever type
// carries the absence: `undefined` is NFC and `null` is "null" (a RangeError),
// so a `symbol | undefined` throws only when it holds the symbol, and a
// `Form | undefined` calls `Form`'s `toString` only on a `Form`.
//
// "e" and a combining acute are two units; NFC makes them one, NFD keeps
// two. Each case's control differs only in carrying no absence.

const TEXT = "e\u0301";

function failure(e: unknown): string {
  return e instanceof RangeError ? "RangeError" : e instanceof TypeError ? "TypeError" : "other";
}

// A call whose type is `undefined` is evaluated, then is NFC.
let evaluated = 0;
function noForm(seed: number): undefined {
  evaluated += seed | 0;
  return undefined;
}
function nfd(seed: number): string {
  evaluated += seed | 0;
  return "NFD";
}

export function undefinedCall(seed: number): string {
  evaluated = 0;
  const absent = TEXT.normalize(noForm(seed)).length;
  const control = TEXT.normalize(nfd(seed)).length;
  return `${evaluated} ${absent} ${control}`;
}

// A symbol throws; its absence does not.
function bySymbol(form: symbol | undefined): number {
  try {
    // @ts-expect-error: `ToString` of a symbol throws, which is the point.
    return TEXT.normalize(form).length;
  } catch (e) {
    return failure(e) === "TypeError" ? -1 : -2;
  }
}
function byPresentSymbol(form: symbol): number {
  try {
    // @ts-expect-error: as above, with no absence.
    return TEXT.normalize(form).length;
  } catch (e) {
    return failure(e) === "TypeError" ? -1 : -2;
  }
}

export function symbolOrUndefined(seed: number): string {
  const symbol = Symbol("form" + (seed | 0));
  const either = (seed | 0) % 2 === 0 ? undefined : symbol;
  return [bySymbol(undefined), bySymbol(symbol), bySymbol(either), byPresentSymbol(symbol)].join(" ");
}

// An object converts through its `toString`; its absence never calls it.
let converted = 0;
class Form {
  readonly name: string;
  constructor(name: string) {
    this.name = name;
  }
  toString(): string {
    converted++;
    return this.name;
  }
}
function byForm(form: Form | undefined): number {
  // @ts-expect-error: `ToString` of an object calls its `toString`.
  return TEXT.normalize(form).length;
}
function byPresentForm(form: Form): number {
  // @ts-expect-error: as above, with no absence.
  return TEXT.normalize(form).length;
}

export function objectOrUndefined(seed: number): string {
  converted = 0;
  const form = new Form((seed | 0) % 2 === 0 ? "NFD" : "NFKD");
  const either = (seed | 0) % 3 === 0 ? undefined : form;
  return [byForm(undefined), byForm(form), byForm(either), byPresentForm(form), converted].join(" ");
}

// `null` is "null", which no form is named.
function byNullable(form: Form | null): string {
  try {
    // @ts-expect-error: `ToString(null)` is "null".
    return String(TEXT.normalize(form).length);
  } catch (e) {
    return failure(e);
  }
}

export function objectOrNull(seed: number): string {
  const form = new Form((seed | 0) % 2 === 0 ? "NFC" : "NFD");
  return [byNullable(null), byNullable(form)].join(" ");
}
