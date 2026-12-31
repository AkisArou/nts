// run: build
//
// A module statement that is refused is skipped, and it leaves `t` unset. What
// reads `t` before it still runs, and so does every statement that does not
// need `t`. The first one that does stops the program by name, with the
// refusal. It used to be dropped, so the program ended with exit code 0 having
// printed less than its source says; and `two`, which calls through `say`,
// followed a null pointer when the call threw (#1955).
//
// The control is `tests/programs/an-empty-array-where-any-is-wanted`, whose
// module makes the same calls with nothing refused.
let t = "";
const say = (x: string): string => {
  t += x + " ";
  return x;
};
function two(v: any): void {
  if (v === null) throw new TypeError("no");
  say("two");
}
function attempt(f: (v: any) => void, v: any): void {
  try {
    f(v);
  } catch (e) {
    say("caught");
  }
}
console.log(`before [${t}]`);
attempt(two, null);
attempt(two, Object.setPrototypeOf({}, null));
console.log("not reading it");
console.log(`after [${t}]`);
console.log("never reached");
