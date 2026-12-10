// A Set whose every writer adds a number keeps raw doubles (#1125): a column
// of numbers, with no tag on any element, so nothing it does is a count.
//
// The Set is filled past two growths, walked while it grows again and loses
// an element ahead of the walk, cleared and refilled, and copied out. Every
// add, has, delete, element read and bulk copy is a raw helper, and the only
// count in the function is the Set's own release where it dies. The copy is
// an array of numbers, released the same way.

export function work(n: number): number {
  const marks = new Set<number>();
  for (let i = 0; i < 16 + n; i = i + 1) marks.add(i * 0.5);
  marks.add(-0);
  marks.add(NaN);
  marks.add(NaN);
  let total = marks.has(0) ? 1 : 0;
  for (const v of marks) {
    if (v === 1) {
      marks.delete(1.5);
      for (let i = 100; i < 120; i = i + 1) marks.add(i);
    }
    if (v === v) total = total + v;
  }
  const copy = [...marks];
  marks.clear();
  marks.add(n);
  return total + copy.length + marks.size;
}
