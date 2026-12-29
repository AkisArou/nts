// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: `answered` is exported, and its caller chooses
//
// The caller reads numbers out of the rows it is answered. The control is the
// same function called from inside the program
// (`tests/programs/arrays-inside-what-the-program-made-seen-as-unknown`).
export function answered(seed: number): number[][] {
  const row: number[] = [seed, 2];
  const wide: unknown[] = row;
  wide[0] = "written";
  return [row];
}
