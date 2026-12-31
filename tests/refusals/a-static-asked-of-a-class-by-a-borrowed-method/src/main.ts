// expect: NTS1001 whether a function type has a key: what it holds is not a list of names here
//
// A class has its statics, a `name` and a `prototype`, and gains a static of
// its own when one it inherits is assigned through it. No layout lists those,
// so the question is refused rather than answered from the class's token.
class Settings {
  static limit = 10;
}
class Strict extends Settings {
  static own = 1;
}
const has = [
  Object.prototype.hasOwnProperty.call(Strict, "own"),
  Object.prototype.hasOwnProperty.call(Strict, "limit"),
];
if (!has[0] || has[1]) throw new Error("a static was looked for in the wrong class");
