// run: check
// Each evaluation creates a new #method. Instances from one evaluation share it.
// test262/test/language/statements/class/elements/private-method-comparison-multiple-evaluations-of-class.js
// tracks the two-evaluation case with #1914.
function pair(n: number) {
  const C = class {
    #method(): number { return 7; }
    read(): () => number { return this.#method; }
  };
  return [new C(), new C()] as const;
}

export function twoEvaluations(n: number): boolean {
  const [a] = pair(n);
  const [, b] = pair(n);
  return a.read() === b.read();
}

export function oneEvaluation(n: number): boolean {
  const [a, b] = pair(n);
  return a.read() === b.read();
}
