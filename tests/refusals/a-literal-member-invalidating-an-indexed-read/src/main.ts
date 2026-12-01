// expect: NTS1001 an indexed read after a captured literal member changes its index or storage (see #1296)
export function affectedIndexAfterGetter(change: number): number | undefined {
  const items = [11, 22, 33];
  const alias = items;
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2];
  return undefined;
}
