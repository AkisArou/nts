// **An `Iterable<number>` that an interface's method answers is walked.**
//
// `Manual#values` returns a literal whose `next` captures, so the literal holds
// it in a field, and a walk reads the field where `Iterable<number>`'s layout
// puts it. The walk asks first that the value has that layout, and each value
// here does: one the method answers, and one kept in a `Map`.
//
//   manual     two classes, each answering a literal
//   kept       the values pass through an erased slot
//
// It is the control of `refusals/a-walk-of-an-iterable-an-override-answers-with-
// a-generator` and of `outcomes/a-walk-of-an-iterable-given-a-set-stops-by-name`.
interface Source {
  values(count: number): Iterable<number>;
}

function counting(from: number, count: number): Iterable<number> {
  return {
    [Symbol.iterator]() {
      let index = 0;
      return {
        next(): IteratorResult<number, undefined> {
          if (index === count) return { value: undefined, done: true };
          return { value: from + index++, done: false };
        },
      };
    },
  };
}

class Manual implements Source {
  values(count: number): Iterable<number> {
    return counting(2, count);
  }
}

class Other implements Source {
  values(count: number): Iterable<number> {
    return counting(20, count + 1);
  }
}

export function manual(n: number): string {
  const owners: readonly Source[] = [new Manual(), new Other()];
  let text = "";
  for (const owner of owners) {
    for (const value of owner.values(3)) text += `${value} `;
    const [first, second] = owner.values(2);
    text += `[${first} ${second}] `;
  }
  return `${text}${n}`;
}

export function kept(n: number): string {
  const all = new Map<string, Iterable<number>>();
  all.set("a", counting(1, 2));
  all.set("b", counting(5, 1));
  let text = "";
  for (const one of all.values()) for (const value of one) text += `${value} `;
  return `${text}${n}`;
}
