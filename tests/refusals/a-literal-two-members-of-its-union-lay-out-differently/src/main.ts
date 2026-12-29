// expect: NTS1001 an object literal that two members of its union can be, which lay out what it writes differently, so one object cannot be read as both
//
// `n` is a number in both members, and one keeps it as a value of either kind.
// Nothing in the literal says which member it is, and TypeScript lets the
// program read it as either: an object made as one would be read wrong as the
// other. A literal that writes a property only one member has, or a value only
// one takes, is that member
// (`tests/programs/a-literal-made-as-the-member-its-values-fit`).

type A = { k: string; n: number | string };
type B = { k: string; n: number };

export function made(v: number): A | B {
  return { k: "both", n: v };
}
