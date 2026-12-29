// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: `field` is exported, and its caller chooses
//
// The array is one object further in than a parameter: a field of what the
// caller made. The control is the same function called from inside the program
// (`tests/programs/arrays-inside-what-the-program-made-seen-as-unknown`).
export function field(box: { items: number[] }): number {
  const wide: unknown[] = box.items;
  wide[0] = "written";
  return box.items.length;
}
