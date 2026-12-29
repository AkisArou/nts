// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: `held` is exported, and its caller chooses
//
// Refusing the view takes `held` out of the program after its callback was
// lowered. The callback's class was the only one stored in the field it is
// called through, so with `held` gone the call could enter any callback, itself
// included, and the compiler stopped on a cycle it had not been told of.
let kept: number[] = [1, 2];

export function held(later: Promise<number[]>): Promise<number[]> {
  const wide: unknown[] = kept;
  wide[0] = "written";
  void later.then((items) => {
    kept = items;
  });
  return later;
}
