// expect: NTS1001 whether an array has an index, over elements with no room for a hole
//
// A slot of `(string | undefined)[]` that holds nothing is a hole or a stored
// `undefined`, and says neither: node answers `true,false` here. The type says
// so before the program runs, so this is refused and not a stop at run time.
// `a-key-asked-of-an-object-at-run-time` asks the arrays that can answer.
const names: (string | undefined)[] = new Array<string | undefined>(2);
names[0] = undefined;
const at = (index: number): boolean => index in names;
if (!at(0) || at(1)) throw new Error("a stored undefined and a hole were taken for each other");
