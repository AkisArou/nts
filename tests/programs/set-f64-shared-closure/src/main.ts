// expect-ir: c llvm: count call.extern(nts_set_new_f64) in closed#whole == 2
// expect-ir: c llvm: count call.extern(nts_set_add_f64) in Closure0#call == 1
// expect-ir: c llvm: count call.extern(nts_set_new_f64) in widened == 0
// expect-ir: c llvm: count call.extern(nts_set_new) in widened#whole == 2
// expect-ir: c llvm: count call.extern(nts_set_add) in Closure1#call == 1

// The same closure write can target either allocation. Widening the view of
// b must select tagged storage for both, even when every write adds a number.
export function closed(seed: number): number {
  const a = new Set<number>([11]);
  const b = new Set<number>([21]);
  const selected = seed > 0 ? a : b;
  const add = (value: number) => {
    selected.add(value);
  };
  add(3);
  const view: Set<number> = b;
  view.add(7);
  return a.size * 10 + b.size + (selected.has(3) ? 100 : 0);
}

export function widened(seed: number): number {
  const a = new Set<number>([11]);
  const b = new Set<number>([21]);
  const selected = seed > 0 ? a : b;
  const add = (value: number) => {
    selected.add(value);
  };
  add(3);
  const view: Set<unknown> = b;
  view.add(7);
  return a.size * 10 + b.size + (selected.has(3) ? 100 : 0);
}
