// expect: `gather` cannot be compiled because it calls `pieces`, and it calls `manufactured`
//
// A `for...of` over a generator made in the same body calls `pieces`, then
// `pieces__resume` on the frame `pieces` made. The resumption is no declaration of its
// own -- `suspend` builds it from the generator long after lowering -- so it has no
// refusal row, and a cascade that names it has no root: "it calls `pieces__resume`,
// which nothing in this program defines".
//
// Which of the two calls the cascade met first was block order. In a library a
// throw that nothing catches reaches a host landing (`EntryUnwind::Resuming`), so the
// stack check on `gather`'s recursive call to `pieces` splits its block and moves the
// call behind the loop's resumption; `runtime/node/stream`'s `appendSyncResult` read
// so for fifteen cascades across five runtime projects. The raising copy,
// `gather@raises`, named `pieces@raises__resume` under either unwind.
//
// `refused::missing_callee` names the generator whose frame a missing resumption
// steps, so each cascade rests on the generator's own refusal.
//
// `eval` manufactures the refusal: it is permanently absent, and the subject here is
// only where the cascade through it points.
//
// The control, `gatherFlat`, differs in one thing: nothing recurses through `flat`,
// so no check moves its call, and it named `flat` before the fix too.

function manufactured(): number {
  return eval("1") as number;
}

function* pieces(depth: number): Generator<number[]> {
  if (depth > 0) {
    const nested: number[][] = [];
    gather(nested, depth - 1);
    for (const piece of nested) yield piece;
    return;
  }
  if (depth < -10) throw new RangeError("too shallow");
  yield [manufactured()];
}

function gather(target: number[][], depth: number): void {
  for (const piece of pieces(depth)) target.push(piece);
}

export function collect(depth: number): number {
  const target: number[][] = [];
  gather(target, depth);
  return target.length;
}

/** The raising half: `gather@raises` walks `pieces@raises`. */
export function collectCaught(depth: number): number {
  const target: number[][] = [];
  try {
    gather(target, depth);
  } catch {
    return -1;
  }
  return target.length;
}

/** The control: the same walk with no recursion through the generator. */
function* flat(depth: number): Generator<number[]> {
  if (depth < -10) throw new RangeError("too shallow");
  yield [manufactured()];
}

function gatherFlat(target: number[][], depth: number): void {
  for (const piece of flat(depth)) target.push(piece);
}

export function collectFlat(depth: number): number {
  const target: number[][] = [];
  gatherFlat(target, depth);
  return target.length;
}
