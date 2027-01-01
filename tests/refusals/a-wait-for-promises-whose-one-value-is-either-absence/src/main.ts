// expect: a wait for elements that settle with `null` and `undefined` as one value
//
// `Promise<string | null>` and `Promise<string | undefined>` are one
// representation, so the two records are one layout, and what either settles
// with is a pointer that is null where the string is absent. Stored where any
// value goes, it needs the tag of one absence, and nothing here says which.
//
// The control, `settled` in
// `tests/programs/a-stored-element-keeps-the-absence-its-walk-says`, has
// promises that settle with one of the two.
async function orNull(at: number): Promise<string | null> {
  return at === 1 ? "one" : null;
}
async function orUndefined(at: number): Promise<string | undefined> {
  return at === 1 ? "one" : undefined;
}

class Source {
  [Symbol.iterator]() {
    let at = 0;
    return {
      next() {
        at++;
        if (at < 3) return { value: orNull(at), done: false as const };
        if (at < 5) return { value: orUndefined(at - 2), done: false as const };
        return { value: undefined, done: true as const };
      },
    };
  }
}

export async function walked(n: number): Promise<string> {
  let text = "";
  let value: unknown = n;
  for await (value of new Source()) text += value === null ? "null " : `${String(value)} `;
  return `${text}${n}`;
}
