// `c?.m()` where `c` holds no class is undefined, and nothing after the `?.`
// runs; the static ran all the same. The control asks an object.

let log = "";
function note(n: number): number {
  log += "v" + n;
  return n + 1;
}
function attempt(run: () => unknown): string {
  log = "";
  try {
    return String(run()) + "|" + log;
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message + "|" + log;
  }
}

class Reader {
  static pages = 3;
  static title = "abc";
  static kind(n = 0): string {
    return "reader" + n;
  }
  static self(): typeof Reader {
    return Reader;
  }
  static found(n: number): string | undefined {
    return n > 2 ? "some" : undefined;
  }
}
function maybe(n: number): typeof Reader | undefined {
  log += "m";
  return n > 1 ? Reader : undefined;
}

export function called(n: number): string {
  return attempt(() => maybe(n)?.kind(note(n)) ?? "none");
}
export function read(n: number): string {
  return attempt(() => maybe(n)?.pages) + attempt(() => maybe(n)?.["title"]);
}
export function byAString(n: number): string {
  return attempt(() => maybe(n)?.["kind"]());
}
export function longer(n: number): string {
  return attempt(() => maybe(n)?.kind(note(1)).length) + attempt(() => maybe(n)?.self().kind(4));
}
export function askedTwice(n: number): string {
  return attempt(() => maybe(n)?.self()?.kind(5)) + attempt(() => maybe(n)?.found(n)?.length);
}
export function discarded(n: number): string {
  return attempt(() => {
    maybe(n)?.kind(note(2));
    return maybe(n)?.pages ? "pages" : "no pages";
  });
}

class Book {
  kind(n = 0): string {
    return "book" + n;
  }
}
const book = new Book();
function object(n: number): Book | undefined {
  log += "m";
  return n > 1 ? book : undefined;
}
export function control(n: number): string {
  return attempt(() => object(n)?.kind(note(n)) ?? "none") + attempt(() => object(n)?.kind(note(1)).length);
}
