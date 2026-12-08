// The control and subject recognize the same language with different
// matching expressions. The helper also exercises passing the literal.
function matches(pattern: RegExp, value: string): boolean {
  return pattern.test(value);
}

const inputs = ["ab", "a7z", "xa7z", "a7z\n", ""];

export function subject(): string {
  const pattern = /^(ab|a[0-9]+)z?$/;
  let result = "";
  for (const input of inputs) result += String(matches(pattern, input));
  return result;
}

function matchesText(value: string): boolean {
  const end = value.endsWith("z") ? value.length - 1 : value.length;
  if (end === 2 && value.startsWith("ab")) return true;
  if (end < 2 || !value.startsWith("a")) return false;
  for (let i = 1; i < end; i++) {
    const unit = value.charCodeAt(i);
    if (unit < 48 || unit > 57) return false;
  }
  return true;
}

export function control(): string {
  let result = "";
  for (const input of inputs) result += String(matchesText(input));
  return result;
}

export function finiteRepeats(): string {
  const greedy = /^a{1,2}$/;
  const lazy = /^a{0,2}?$/;
  let result = "";
  for (const input of ["", "a", "aa", "aaa"]) {
    result += String(greedy.test(input)) + String(lazy.test(input));
  }
  return result + String(/^a+$/.test("aaa"));
}

export function priorityAndProgress(): string {
  const greedy = /(a|ab)+/g;
  const lazy = /(?:a|ab)+?/g;
  const backtrack = /^(a|ab)+c$/;
  const repeat = /^(?:a?){2,3}b$/;
  const nullable = /^(?:|a)?b$/;
  return (
    String(greedy.test("aaa")) + greedy.lastIndex +
    String(lazy.test("aaa")) + lazy.lastIndex +
    String(backtrack.test("abc")) +
    String(repeat.test("b")) + String(repeat.test("aab")) +
    String(repeat.test("aaaab")) + String(nullable.test("ab")) +
    String(/^(?:$){2}$/.test(""))
  );
}

export function identity(): string {
  const state: RegExp[] = [];
  for (let i = 0; i < 2; i++) state.push(/a/g);
  const first = state[0]!;
  const second = state[1]!;
  const sticky1 = /a/y;
  const sticky2 = /a/y;
  sticky1.lastIndex = 1.8;
  return (
    String(first === second) + String(first.test("xa")) +
    first.lastIndex + second.lastIndex +
    String(first.test("xa")) + first.lastIndex +
    String(sticky1.test("xa")) + sticky1.lastIndex +
    String(sticky2.test("xa")) + sticky2.lastIndex
  );
}

export function utf16(): string {
  const pattern = /a/g;
  const subject = "𐀀\ud800a";
  return String(pattern.test(subject)) + pattern.lastIndex + String(/^...a$/.test(subject));
}

export function nestedRepeat(): string {
  const pattern = /^(a*)*b$/;
  const short = "a".repeat(12);
  const long = "a".repeat(32768);
  return String(pattern.test(short)) + String(pattern.test(long + "b"));
}

export function erasedMatcher(input: string): boolean {
  const pattern: unknown = /a/;
  return pattern instanceof RegExp && pattern.test(input);
}
