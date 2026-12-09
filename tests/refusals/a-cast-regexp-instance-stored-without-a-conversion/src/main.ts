// expect: `OwnPattern` where a regular expression is wanted
// Every store of a value converts to the type its place is read back at. A
// class asserted as RegExpConstructor keeps its instance at the class, so
// each arm below stores an `OwnPattern` where a RegExp is read back, and
// each must be refused by name at its own store while `kept` still builds
// (node prints `kept`, then `true` for every arm).
//
// `listed` is the control: an array literal's element store, which always
// converted. `mapped`, `mappedInABlock`, `reduced` and `reducedFromTheRight`
// deliver a callback's value into `map`'s result array or `reduce`'s
// accumulator, which did not: the verifier then aborted the whole program
// with no location. `added`, `set`, `keyed`, `entered` and `literal` store
// it erased into a collection of RegExps, and `concatenated` appends it as one
// element, which compiled with nothing refused and handed the instance to the
// runtime as a RegExp when it was read back. Their supported neighbour, a
// genuine RegExp in storage read back erased, is
// tests/programs/a-regexp-stored-in-erased-storage.
class OwnPattern {
  readonly pattern: string;
  constructor(pattern: string) {
    this.pattern = pattern;
  }
  test(text: string): boolean {
    return text === this.pattern;
  }
}

const Target = OwnPattern as unknown as typeof RegExp;

function use(pattern: RegExp, text: string): boolean {
  return pattern.test(text);
}

export function kept(): string {
  return "kept";
}

export function listed(text: string): string {
  const value = new Target("abc");
  const list = [value];
  return String(use(list[0]!, text));
}

export function mapped(text: string): string {
  const value = new Target("abc");
  const list = [text].map((_item) => value);
  return String(use(list[0]!, text));
}

export function mappedInABlock(text: string): string {
  const value = new Target("abc");
  const list = [text].map((_item) => {
    return value;
  });
  return String(use(list[0]!, text));
}

export function reduced(text: string): string {
  const value = new Target("abc");
  const found = [text].reduce((_held: RegExp, _item) => value, /x/);
  return String(use(found, text));
}

export function reducedFromTheRight(text: string): string {
  const value = new Target("abc");
  const found = [text].reduceRight((_held: RegExp, _item) => value, /x/);
  return String(use(found, text));
}

export function added(text: string): string {
  const value = new Target("abc");
  const patterns = new Set<RegExp>();
  patterns.add(value);
  let answer = false;
  for (const pattern of patterns) answer = use(pattern, text);
  return String(answer);
}

export function set(text: string): string {
  const value = new Target("abc");
  const patterns = new Map<string, RegExp>();
  patterns.set("a", value);
  return String(use(patterns.get("a")!, text));
}

export function keyed(text: string): string {
  const value = new Target("abc");
  const patterns = new Map<RegExp, string>();
  patterns.set(value, "a");
  let answer = false;
  for (const [pattern, name] of patterns) answer = use(pattern, text) && name === "a";
  return String(answer);
}

export function entered(text: string): string {
  const value = new Target("abc");
  const patterns: Record<string, RegExp> = {};
  patterns["a"] = value;
  return String(use(patterns["a"]!, text));
}

export function literal(text: string): string {
  const value = new Target("abc");
  const patterns: Record<string, RegExp> = { a: value };
  return String(use(patterns["a"]!, text));
}

export function concatenated(text: string): string {
  const value = new Target("abc");
  const patterns = [/x/].concat(value);
  return String(use(patterns[1]!, text));
}
