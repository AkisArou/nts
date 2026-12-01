// expect: NTS1001 an indexed write through a captured array that may leave holes (see #488)
//
// #488 owns the representation of holes. The corpus witness is
// proofs/length-accessor-destructure-literal-setter.ts.
export function sparse(value: number): number {
  const items = [1, 2, 3];
  const hook = {
    set item(next: number) {
      items[5] = next;
    },
  };
  hook.item = value;
  return items.length;
}

export function dense(value: number): number {
  const items = [1, 2, 3];
  const hook = {
    set item(next: number) {
      const index = 0;
      if (index < items.length) items[index] = next;
    },
  };
  hook.item = value;
  return items[0];
}

export function append(value: number): number {
  const items = [1, 2, 3];
  const hook = {
    set item(next: number) {
      items[items.length] = next;
    },
  };
  hook.item = value;
  return items.length;
}
