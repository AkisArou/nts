abstract class Constraint {
  abstract isSatisfied(): boolean;

  chooseOverridden(v: Variable): Constraint | null {
    let overridden: Constraint | null;
    if (this.isSatisfied()) {
      overridden = v.determinedBy;
    } else {
      overridden = null;
    }
    return overridden;
  }
}

class EditConstraint extends Constraint {
  declare satisfied: boolean;

  constructor(satisfied: boolean) {
    super();
    this.satisfied = satisfied;
  }

  isSatisfied(): boolean {
    return this.satisfied;
  }
}

class Variable {
  declare determinedBy: Constraint | null;

  constructor(c: Constraint | null) {
    this.determinedBy = c;
  }
}

export function work(seed: number): number {
  const c = new EditConstraint(seed > 0);
  const v = new Variable(c);
  return c.chooseOverridden(v) === null ? 0 : 1;
}
