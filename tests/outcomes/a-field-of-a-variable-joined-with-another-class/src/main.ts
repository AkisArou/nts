// run: check
// sanitizer: address
//
// A field read through a variable that a loop, a `switch` or a closure gave
// another class reads that object's own field. The variable was typed by the
// first object's exact class, so the read used that class's offset on the
// other object: `Wide` keeps `name` where `Tight` has a number, and the read
// took the number's bits for a string. Fixed with #1826
// (`hir/lower/branch_values.rs`, `carried_type`); calls are
// tests/programs/a-class-variable-joined-with-another-class.
//
// The control holds one class.

interface Named {
  name: string;
}

class Wide implements Named {
  name: string;
  constructor(n: number) {
    this.name = "wide" + n;
  }
}

class Tight implements Named {
  weight: number;
  height: number;
  name: string;
  constructor(n: number) {
    this.weight = n;
    this.height = n + 0.5;
    this.name = "tight" + n;
  }
}

export function control(n: number): string {
  let named: Named = new Tight(n);
  for (let i = 0; i < 2; i++) named = new Tight(n + i);
  return named.name;
}

export function fromWide(n: number): string {
  let named: Named = new Wide(n);
  let seen = "";
  for (let i = 0; i < 3; i++) {
    seen += named.name;
    named = new Tight(n + i);
  }
  return seen + named.name;
}

export function fromTight(n: number): string {
  let named: Named = new Tight(n);
  let i = 0;
  while (i < 2) {
    named = new Wide(n + i);
    i++;
  }
  return named.name;
}

export function throughASwitch(n: number): string {
  let named: Named = new Tight(n);
  switch (n) {
    case 1:
      named = new Wide(n);
      break;
    case 2:
      named = new Wide(n + 1);
  }
  return named.name;
}

export function givenByAClosure(n: number): string {
  let named: Named = new Tight(n);
  const replace = (): void => {
    named = new Wide(n);
  };
  const before = named.name;
  replace();
  return before + named.name;
}
