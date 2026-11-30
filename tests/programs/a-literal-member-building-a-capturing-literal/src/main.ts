export function run(n: number): number {
  const outer = {
    get value(): number {
      let count = n;
      const inner = {
        get next(): number { return ++count; },
      };
      return inner.next * 10 + inner.next;
    },
  };
  return outer.value;
}
