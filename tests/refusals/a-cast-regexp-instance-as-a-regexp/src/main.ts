// expect: `OwnPattern` where a regular expression is wanted
// A class asserted as RegExpConstructor constructs its own instance. The
// control keeps it at its class and passes a literal on as a RegExp; the
// subject passes the instance itself where a RegExp is wanted, which has no
// matcher to call (node: `true`). tests/typescript/builtin-identity/
// cast-regexp-constructor.ts is the compiled route.
class OwnPattern {
  readonly pattern: string;
  constructor(pattern: string) {
    this.pattern = pattern;
  }
  test(text: string): boolean {
    return text === this.pattern;
  }
}

function use(pattern: RegExp, text: string): boolean {
  return pattern.test(text);
}

export function control(text: string): string {
  const Target = OwnPattern as unknown as typeof RegExp;
  const value = new Target("abc");
  return String(value.test(text)) + String(use(/b/, text));
}

export function subject(text: string): string {
  const Target = OwnPattern as unknown as typeof RegExp;
  const value = new Target("abc");
  return String(value.test(text)) + String(use(value, text));
}
