// expect: a walk of an interface that a method of the program answers with a generator
//
// `values` is declared to answer an `Iterable<number>`. `Manual` answers a
// literal, which holds its `next` in a field; `Generated` answers a generator,
// whose frame has no such field. A walk that read the field of whichever arrived
// ended in a segfault. It is refused until a walk steps whichever arrives, as an
// array pattern over a value of unknown type does.
//
// The control, `tests/programs/an-iterable-an-interface-method-answers`, has the
// same interface and no generator.
interface Source {
  values(count: number): Iterable<number>;
}

class Generated implements Source {
  *values(count: number): Generator<number, void, undefined> {
    for (let index = 0; index < count; index++) yield index + 2;
  }
}

class Manual implements Source {
  values(count: number): Iterable<number> {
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
}

export function walked(n: number): string {
  const owners: readonly Source[] = [new Generated(), new Manual()];
  let text = "";
  for (const owner of owners) for (const value of owner.values(3)) text += `${value} `;
  return `${text}${n}`;
}
