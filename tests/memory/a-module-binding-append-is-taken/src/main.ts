// `string-append` with the accumulator in a module binding instead of a local.
//
// The binding is a slot, not an SSA name, so the append is in place only when
// the load of `out` takes the binding's reference and hands it to the append,
// and the store that puts the result back gives nothing back (`own::taking`).
// A load that copied the reference held the string twice, so the append saw
// a count of two and copied the whole string every time.

let out = "";

export function work(n: number): number {
  out = "";
  for (let i = 0; i < 16 + n; i = i + 1) {
    out = out + "x";
  }
  return out.length;
}
