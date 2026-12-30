// expect: lowers
//
// The two blocks write different bindings called v. The shorthand property
// reads the key v and stores through the checker-selected local binding.
export function twoBlocksOneName(): number {
  let total = 0;
  {
    let v = 1;
    ({ v } = { v: 3 });
    total += v;
  }
  {
    let v = 2;
    ({ v } = { v: 4 });
    total += v;
  }
  return total;
}
