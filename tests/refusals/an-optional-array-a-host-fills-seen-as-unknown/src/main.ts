// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: `optional` is exported, and its caller chooses
//
// `number[] | undefined` is the array where there is one. The control is the
// same function called from inside the program
// (`tests/programs/arrays-inside-what-the-program-made-seen-as-unknown`).
export function optional(items: number[] | undefined): number {
  if (items === undefined) return 0;
  const wide: unknown[] = items;
  wide[0] = "written";
  return items.length;
}
