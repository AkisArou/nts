class Scratch {
  value: number;
  constructor(value: number) {
    this.value = value;
  }
}

let published: Scratch | null = null;

class Constraint {
  evaluate(scratch: Scratch): number {
    return scratch.value + 1;
  }
}

class ScalingConstraint extends Constraint {
  override evaluate(scratch: Scratch): number {
    published = scratch;
    return scratch.value * 2;
  }
}

const ordinary = new Constraint();
const scaling = new ScalingConstraint();

function execute(constraint: Constraint, start: number): number {
  let total = 0;
  for (let i = 0; i < 2 + (start & 1); i++) {
    const scratch = new Scratch(start + i);
    total += constraint.evaluate(scratch);
  }
  return total;
}

export function work(start: number): number {
  const last = (start & 1) === 0 ? ordinary : scaling;
  const total = execute(ordinary, start)
    + execute(ordinary, start + 1)
    + execute(ordinary, start + 2)
    + execute(ordinary, start + 3)
    + execute(ordinary, start + 4)
    + execute(last, start + 5);
  const seen = published;
  published = null;
  return total + (seen === null ? 0 : seen.value);
}
