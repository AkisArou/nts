// The checker narrows flag to false at the assignment. The closure can
// overwrite it before the branch, including when a pattern declared it.
export function subject(n: number): number {
  let [flag] = [false];
  flag = false;
  const set = () => { flag = n > 0; };
  set();
  return flag ? 1 : 0;
}
