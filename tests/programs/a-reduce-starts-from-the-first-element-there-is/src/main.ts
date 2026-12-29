// `reduce` with no seed starts from the first element the array has, after any
// holes, and `reduceRight` from the last one. An array of nothing but holes has
// none, and throws the TypeError an empty array does. The control has no hole.

type Slot = number | undefined;

function folded(items: Slot[], backwards: boolean): string {
  let visits = "";
  const add = (sum: Slot, value: Slot, at: number): Slot => {
    visits += `${at},`;
    return (sum ?? 100) * 2 + (value ?? 50);
  };
  try {
    const result = backwards
      ? items.reduceRight((sum, value, at) => add(sum, value, at))
      : items.reduce((sum, value, at) => add(sum, value, at));
    return `${result === undefined ? "undefined" : result.toFixed(2)} ${visits}`;
  } catch (error) {
    return `${error instanceof TypeError} ${visits}`;
  }
}

export function leading(seed: number): string {
  return folded([, , seed, undefined, 3], false) + folded([seed, 2, , ,], true);
}

export function between(seed: number): string {
  return folded([seed, , 3], false) + folded([seed, , 3], true);
}

export function only(seed: number): string {
  return folded([, seed, ,], false) + folded([, seed, ,], true);
}

export function none(): string {
  return folded(new Array<Slot>(3), false) + folded(new Array<Slot>(3), true) + folded([], false);
}

export function anUndefinedIsAnElement(seed: number): string {
  return folded([, undefined, seed], false) + folded([seed, undefined, ,], true);
}
