// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: `nested` is exported, and its caller chooses
//
// Whoever calls `nested` made the rows, and their type says each holds
// numbers, so the program cannot give them slots that hold any value. The
// control is the same function called from inside the program
// (`tests/programs/arrays-inside-what-the-program-made-seen-as-unknown`).
export function nested(rows: number[][]): number {
  const wide: unknown[] = rows[0];
  wide[0] = "written";
  return rows.length;
}
