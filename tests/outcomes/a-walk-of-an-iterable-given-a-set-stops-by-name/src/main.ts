// A `for…of` over an `Iterable<number>` that holds its `next` in a field where
// an object literal arrives, and is a `Set` once. node walks the `Set` and
// reports set=7.
//
// The walk reads the field where the interface's layout puts it, and a `Set` has
// none. It asks for the object's class first and stops by name: "a walk of an
// interface over a value that is no object of a class implementing it". Without
// that test it was a segfault. A walk that steps whichever arrives turns this into agreement.
//
// The values pass through a `Map`, whose slot is erased. The one-change control
// is `literal`: the same `total` handed an object literal.
function counting(count: number): Iterable<number> {
  return {
    [Symbol.iterator]() {
      let index = 0;
      return {
        next(): IteratorResult<number, undefined> {
          if (index === count) return { value: undefined, done: true };
          return { value: index++ + 2, done: false };
        },
      };
    },
  };
}

function total(values: Iterable<number>): number {
  let sum = 0;
  for (const value of values) sum += value;
  return sum;
}

const kept = new Map<string, Iterable<number>>();
kept.set("literal", counting(3));
kept.set("set", new Set([3, 4]));
for (const [name, values] of kept) observe(name, String(total(values)));
done();
