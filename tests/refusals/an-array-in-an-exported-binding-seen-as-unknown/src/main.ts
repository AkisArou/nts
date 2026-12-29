// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: `table` is exported, and its importer reads it
//
// The array is a field of an object an importer reads. The control is the same
// binding kept inside the program
// (`tests/programs/arrays-inside-what-the-program-made-seen-as-unknown`).
export const table: { rows: number[] } = { rows: [1, 2] };

export function changed(): number {
  const wide: unknown[] = table.rows;
  wide[0] = "written";
  return table.rows.length;
}
