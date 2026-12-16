// A string's length read after an `await` in a `try`, and again in the
// `catch` the await rejects into, which a later `throw` in the try reaches
// as well. The rejection leaves the try before the first read, so the
// handler cannot reuse it: `hir::cse` once replaced the
// handler's read with the try's, and the resumed function read a value that
// was never computed on that path (invalid HIR: NotDominated).
//
// `before` is the control: its first read comes before the `await`, so it
// dominates the handler and one read serves both.

export async function after(text: string, n: number): Promise<number> {
  let total = 0;
  try {
    await (n > 0 ? Promise.resolve(n) : Promise.reject(new Error("rejected")));
    total += text.length;
    if (n > 5) throw new Error("large");
  } catch {
    total -= text.length;
  }
  return total;
}

export async function before(text: string, n: number): Promise<number> {
  let total = text.length;
  try {
    await (n > 0 ? Promise.resolve(n) : Promise.reject(new Error("rejected")));
    total += text.length;
    if (n > 5) throw new Error("large");
  } catch {
    total -= text.length;
  }
  return total;
}
