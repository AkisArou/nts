// expect: `OwnPattern` where a regular expression is wanted
// The sibling of a-cast-regexp-instance-as-a-regexp through a concise arrow
// body, which returned its value without the coercion a block body's
// `return` applies: the verifier then aborted the whole program with no
// location. The control's concise arrow returns a captured RegExp literal;
// the subject's returns a captured instance of a class asserted as
// RegExpConstructor (node: `true`).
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

export function control(text: string): string {
  const value = /abc/;
  const make = () => value;
  return String(use(make(), text));
}

export function subject(text: string): string {
  const value = new Target("abc");
  const make = () => value;
  return String(use(make(), text));
}
