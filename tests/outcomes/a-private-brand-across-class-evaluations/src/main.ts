// run: check
// The brand belongs to one evaluation of C. A second instance of that same
// class passes the check. An instance from another evaluation throws.
function pair(n: number) {
  const C = class {
    #x = 7;
    get(): number { return this.#x; }
  };
  return [new C(), new C()] as const;
}

export function twoEvaluations(n: number): string {
  const [a] = pair(n);
  const [, b] = pair(n);
  try {
    return String(a.get.call(b));
  } catch (e) {
    return (e as Error).name;
  }
}

export function oneEvaluation(n: number): string {
  const [a, b] = pair(n);
  try {
    return String(a.get.call(b));
  } catch (e) {
    return (e as Error).name;
  }
}
