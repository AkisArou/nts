// `{ ...prev, ...partial }` with `partial: Partial<State>`: a class component's
// `setState` merge (runtime/react/CLASS-COMPONENTS.md, "State merges by type").
// A key the partial does not have keeps the earlier value, and one it has as
// `undefined` takes it.

type State = { count: number; label: string; flag: boolean };

function merge(prev: State, partial: Partial<State>): State {
  return { ...prev, ...partial };
}

export function merged(n: number): string {
  const first: State = { count: n, label: "a", flag: false };
  const one = merge(first, { count: n + 1 });
  const two = merge(one, { label: "b" + n, flag: true });
  const same = merge(two, {});
  return `${one.count} ${one.label} ${one.flag} ${two.count} ${two.label} ${two.flag} ${same.count} ${same.label}`;
}

/** The merge the React stage writes, one field at a time. */
export function control(n: number): string {
  const prev: State = { count: n, label: "a", flag: false };
  const partial: Partial<State> = { count: n + 1 };
  const count = "count" in partial ? partial.count! : prev.count;
  return `${count} ${prev.label} ${prev.flag}`;
}
