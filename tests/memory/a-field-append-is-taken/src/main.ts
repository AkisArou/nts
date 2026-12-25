// `string-append` with the accumulator in a field of the object a method runs
// on.
//
// `this.out` is a slot: the append is in place only when its load takes the
// field's reference and hands it to the append, and the store that puts the
// result back gives nothing back (`own::taking`). A load that copied the
// reference held the string twice, so every append copied it.

class Writer {
  out = "";

  fill(n: number): number {
    this.out = "";
    for (let i = 0; i < 16 + n; i = i + 1) {
      this.out = this.out + "x";
    }
    return this.out.length;
  }
}

const WRITER = new Writer();

export function work(n: number): number {
  return WRITER.fill(n);
}
