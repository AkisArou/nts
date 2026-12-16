abstract class Constraint {
  abstract chooseMethod(mark: number): "forward" | "backward" | null;

  satisfy(mark: number): number {
    const chosen = this.chooseMethod(mark);
    return chosen === null ? 1 : chosen === "forward" ? 2 : 3;
  }
}

class Unary extends Constraint {
  satisfied = false;

  chooseMethod(mark: number) {
    this.satisfied = mark > 2;
    return null;
  }
}

// The return annotation is the only difference from Unary.chooseMethod.
class AnnotatedUnary extends Constraint {
  satisfied = false;

  chooseMethod(mark: number): "forward" | "backward" | null {
    this.satisfied = mark > 2;
    return null;
  }
}

class Binary extends Constraint {
  chooseMethod(mark: number) {
    return mark > 4 ? "forward" : mark > 1 ? "backward" : null;
  }
}

class Forward extends Constraint {
  chooseMethod(_mark: number): "forward" {
    return "forward";
  }
}

function satisfyBoth(first: Constraint, mark: number): number {
  const all: Constraint[] = [first, new Binary()];
  let total = 0;
  for (const constraint of all) total = total * 4 + constraint.satisfy(mark);
  return total;
}

export function inferred(mark: number): number {
  return satisfyBoth(new Unary(), mark);
}

export function annotated(mark: number): number {
  return satisfyBoth(new AnnotatedUnary(), mark);
}

export function literal(mark: number): number {
  return satisfyBoth(new Forward(), mark);
}

let calls = 0;

function touch(mark: number) {
  calls += mark;
  return null;
}

export function free(mark: number): number {
  return touch(mark) === null ? calls : -1;
}
