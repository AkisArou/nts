// expect: an optional method whose structural dispatch family is incomplete
//
// An instance viewed through Missing can meet Signal's shape and still have a
// method with an incompatible signature. That slot cannot be called using
// Signal's ABI. It also cannot be treated as absent.
// The control is programs/a-closure-calling-an-optional-interface-method,
// where every implementation meets the contract.
interface Signal {
  tag: number;
  run?(n: number): number;
}

class Missing {
  tag = 1;
}

class Incompatible extends Missing {
  run(text: string): number {
    return text === "ok" ? 9 : 7;
  }
}

class Quiet implements Signal {
  tag = 1;
  run(n: number): number { return n; }
}

function missingView(n: number): Missing {
  return n === 5 ? new Incompatible() : new Missing();
}

function call(s: Signal, n: number): number {
  return s.run!(n);
}

export function probe(n: number): number {
  const choices: Signal[] = [new Quiet(), missingView(n)];
  return call(choices[n & 1], n);
}
