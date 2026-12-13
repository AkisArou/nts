// **A module string read into a local, then reset, is still read through the
// local.** `order = evaluated` keeps the string the two appends built, and
// `evaluated = ""` gives up the module's reference to it. Under `--rc` the
// local held no reference of its own: the reset freed the string, and the
// concatenation after it allocated its result in the same storage and copied
// `order` out of it, answering `true,tr,1` where node answers `true,fw,1`.
// Reduced from `a-dynamic-import`'s `options`.
//
// The control, `a-module-string-read-after-its-reset-control`, differs in one
// thing: the reset comes after the concatenation, so no alias is read across it.
let evaluated = "";

export function options(n: number): string {
  evaluated = "";
  evaluated += "f";
  evaluated += "w";
  const order = evaluated;
  evaluated = "";
  return String(n > 0) + "," + order + "," + n;
}
