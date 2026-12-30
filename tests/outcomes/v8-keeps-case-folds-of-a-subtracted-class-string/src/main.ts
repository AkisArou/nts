// run: check
// ECMA-262 CompileToCharSet folds both operands before ClassSubtraction under
// i and v. The two operands have the same canonical k for k, K and U+212A.
// https://tc39.es/ecma262/#sec-compiletocharset
// V8 in Node 26.13.0 removes k but still matches K and U+212A for [\w--\q{k}].
// The control drops just the subtraction; both engines match all three.
const FOLDS = ["k", "K", "\u212A", "s"];

function each(pattern: RegExp): string {
  let answer = "";
  for (const value of FOLDS) answer += pattern.test(value) ? "1" : "0";
  return answer;
}

export function unicodeSetsIgnoreCase(): string {
  return each(/^[\w--\q{k}]$/iv);
}

export function control(): string {
  return each(/^[\w]$/iv);
}
