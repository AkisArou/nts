// The control of `a-module-string-read-after-its-reset`: the same module string,
// the same appends and the same concatenation, with the reset after the
// concatenation instead of before it, so nothing reads `order` once the module
// has given the string up.
let evaluated = "";

export function options(n: number): string {
  evaluated = "";
  evaluated += "f";
  evaluated += "w";
  const order = evaluated;
  const answer = String(n > 0) + "," + order + "," + n;
  evaluated = "";
  return answer;
}
