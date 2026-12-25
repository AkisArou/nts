// `out += piece` in a loop, where `out` is a module-scope `let`.
//
// `str-append-loop`'s work with the accumulator in a module binding instead of
// a local: same pieces, same order, same checksum. That row is its control,
// and the two should count alike. A module binding is a slot the program can
// reach from anywhere, so the append is in place only when the load of `out`
// takes the binding's reference (`own::taking`) and hands it to the append;
// a load that copied the reference left the string shared, so every append
// copied the whole string, which made the loop quadratic.
//
// The checksum reads every 64th unit through the binding, so a read of a
// module-scope string is in the row too.
function next(x: number): number {
  return (Math.imul(x, 1664525) + 1013904223) | 0;
}

function words(count: number, shortest: number, longest: number, state: number): string[] {
  const out: string[] = [];
  let x = state;
  for (let i = 0; i < count; i++) {
    x = next(x);
    const length = shortest + ((x >>> 24) % (longest - shortest + 1));
    let word = "";
    for (let k = 0; k < length; k++) {
      x = next(x);
      word += String.fromCharCode(97 + ((x >>> 24) % 26));
    }
    out.push(word);
  }
  return out;
}

const PIECES = words(64, 1, 24, 13);

let out = "";

export function work(seed: number): number {
  const s = (seed | 0) & 63;
  out = "";
  for (let i = 0; i < 4096; i++) {
    out += PIECES[(i * 13 + s) & 63]!;
  }
  let h = 0;
  for (let k = 0; k < out.length; k += 64) {
    h = (h * 31 + out.charCodeAt(k)) | 0;
  }
  return (h * 31 + out.length) | 0;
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
