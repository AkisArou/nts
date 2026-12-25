// Reading characters, `TEXT.charCodeAt(i)` and `TEXT[i] === "x"`, from a
// module-scope `let` built by appending to it at module scope.
//
// `str-index-read`'s work with the text in a module binding that the module
// writes, instead of a `const` a function returns: same text, same reads.
// That row is its control, and the two should count alike. A `let` is read
// from its binding on every use, where nothing between two reads writes it,
// and the 4,096 appends that build it go through the binding too; before
// they took the binding's reference (`own::taking`), each one copied the
// whole string.
function next(x: number): number {
  return (Math.imul(x, 1664525) + 1013904223) | 0;
}

let TEXT = "";
{
  let x = 17;
  for (let i = 0; i < 4096; i++) {
    x = next(x);
    TEXT += String.fromCharCode(97 + ((x >>> 24) % 26));
  }
}

export function work(seed: number): number {
  const step = seed | 0;
  let total = 0;
  for (let i = 0; i < TEXT.length; i++) {
    total = (total + TEXT.charCodeAt(i) * step) | 0;
    if (TEXT[i] === "x") {
      total = (total + i) | 0;
    }
  }
  return total;
}

/**
 * The input the harness calls `work` with.
 *
 * Declared here because this is the only file that knows it. Every driver --
 * native, JVM and node -- is generated from this and the exported function
 * above, so the workload is stated once instead of once per lane. It is
 * `volatile` in each of them: a loop-invariant argument lets the optimiser
 * hoist the whole call out of the timed region and report an impressive zero.
 */
export const seed = 3;
