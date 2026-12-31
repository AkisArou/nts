// expect: a `next()` whose records hold `null` and `undefined` as one `value`
//
// `string | null` and `string | undefined` are one representation, a pointer that
// is null where the string is absent, so the two records are one layout. Which
// absence a null pointer is was in the type of the record, and a step has only
// the object.
//
// The control, `tests/programs/a-walk-reads-which-absence-a-record-holds`, has
// records that hold one of the two each, and records whose slot tells which.
function orNull(at: number): string | null {
  return at === 1 ? "one" : null;
}
function orUndefined(at: number): string | undefined {
  return at === 1 ? "one" : undefined;
}

class Source implements Iterable<string | null | undefined> {
  [Symbol.iterator](): Iterator<string | null | undefined> {
    let at = 0;
    return {
      next() {
        at++;
        if (at < 3) return { value: orNull(at), done: false };
        if (at < 5) return { value: orUndefined(at - 2), done: false };
        return { value: undefined, done: true };
      },
    };
  }
}

export function walked(n: number): string {
  let text = "";
  for (const value of new Source()) text += value === null ? "null " : `${value} `;
  return `${text}${n}`;
}
