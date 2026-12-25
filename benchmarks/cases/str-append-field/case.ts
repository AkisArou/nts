// `this.out += piece` in a loop, where `out` is a field of the object a method
// runs on.
//
// `str-append-loop`'s work with the accumulator in a field instead of a local:
// same pieces, same order, same checksum. That row is its control, and the two
// should count alike. The append is in place only when the load of
// `this.out` takes the field's reference (`own::taking`) and hands it to the
// append; a load that copied the reference left the string shared, so every
// append copied the whole string. A serializer or template writer that keeps
// its buffer on `this` is this loop.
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

class Writer {
  out = "";

  write(s: number): void {
    this.out = "";
    for (let i = 0; i < 4096; i++) {
      this.out += PIECES[(i * 13 + s) & 63]!;
    }
  }
}

const WRITER = new Writer();

export function work(seed: number): number {
  WRITER.write((seed | 0) & 63);
  const out = WRITER.out;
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
