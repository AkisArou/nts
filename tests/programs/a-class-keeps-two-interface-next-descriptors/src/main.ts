interface OptionalNext {
  next(value?: number): number;
  optionalTag(): number;
}

interface PlainNext {
  next(): number;
  plainTag(): number;
}

class DualStepper implements OptionalNext, PlainNext {
  private total: number;

  constructor(input: number) {
    this.total = input;
  }

  next(): number {
    return ++this.total;
  }

  optionalTag(): number {
    return 3;
  }

  plainTag(): number {
    return 7;
  }
}

class Routes {
  #optional: OptionalNext | null = null;
  #plain: PlainNext | null = null;

  constructor(step: DualStepper) {
    this.#optional = step;
    this.#plain = step;
  }

  optional(): number {
    let evaluated = 0;
    const step = this.#optional;
    if (step === null) return -1;
    return step.next(++evaluated) * 100 + step.optionalTag() + evaluated;
  }

  plain(): number {
    const step = this.#plain;
    if (step === null) return -1;
    return step.next() * 100 + step.plainTag();
  }
}

export function throughBoth(input: number): number {
  const routes = new Routes(new DualStepper(input));
  return routes.optional() * 1000 + routes.plain();
}
