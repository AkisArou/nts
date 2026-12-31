// An optional member passed where the parameter has a default: absence takes
// the default, and every present value, NaN included, does not.
interface Step {
  by?: number | undefined;
  on?: boolean | undefined;
  at?: 1 | 2 | undefined;
}

let evaluated = 0;

function ten(): number {
  evaluated += 1;
  return 10;
}

function add(value: number, by: number = ten()): number {
  return value + by;
}

function flag(on: boolean = true): string {
  return on ? "on" : "off";
}

function place(at: number = 7): number {
  return at;
}

function run(step: Step | undefined): string {
  return `${add(1, step?.by)} ${flag(step?.on)} ${place(step?.at)}`;
}

class Counter {
  readonly value: number;

  constructor(value: number = 5) {
    this.value = value;
  }

  static of(step: Step): Counter {
    return new Counter(step.by);
  }
}

export function absent(): string {
  evaluated = 0;
  return `${run(undefined)} ${run({})} ${new Counter().value} ${Counter.of({}).value} ${evaluated}`;
}

export function present(n: number): string {
  evaluated = 0;
  return `${run({ by: n, on: false, at: 2 })} ${Counter.of({ by: n }).value} ${evaluated}`;
}

export function controlWrittenArguments(n: number): string {
  evaluated = 0;
  return `${add(1, n)} ${flag(false)} ${place(2)} ${new Counter(n).value} ${evaluated}`;
}
