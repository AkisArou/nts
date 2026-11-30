// expect: a cycle between literal member capture plans
class C {
  value: number;
  constructor(n: number, x = {
    get value(): number { return new C(0).value + n; },
  }) {
    this.value = x.value;
  }
}
export function run(n: number): number { return new C(n).value; }
export function control(n: number): number { return n + 1; }
