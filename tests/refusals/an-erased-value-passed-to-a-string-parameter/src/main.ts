// expect: NTS1001 an erased value where a concrete representation is wanted

// The boundary `hir::reference_presence` leans on: a parameter declared
// `string` that only direct calls enter is held present when every call
// passes a string, so an `any` passed there must not arrive unchecked. In
// node, `units(parsed, 0)` returns 0 without reading `s`, which is `null`
// here; a native program that loaded `s`'s units at the loop's entry would
// read through the null. The control is `units("text", 0)`, which compiles.

function units(s: string, limit: number): number {
  let total = 0;
  for (let i = 0; i < limit; i++) total += s.charCodeAt(i % s.length);
  return total;
}

const parsed: any = JSON.parse("null");
export const answer = units("text", 2) + units(parsed, 0);
