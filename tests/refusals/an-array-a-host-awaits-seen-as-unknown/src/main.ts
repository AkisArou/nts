// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: `awaited` is exported, and its caller chooses
//
// The caller made the array its promise settles with. The control is the same
// function called from inside the program
// (`tests/programs/arrays-inside-what-the-program-made-seen-as-unknown`).
export async function awaited(later: Promise<number[]>): Promise<number> {
  const items = await later;
  const wide: unknown[] = items;
  wide[0] = "written";
  return items.length;
}
