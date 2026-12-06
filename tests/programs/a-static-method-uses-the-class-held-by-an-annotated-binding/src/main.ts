class A {
  static get(): number {
    return 23;
  }
}

class Wide {
  static get(): number | string {
    return "wide";
  }
}

class Quiet {
  static get(value: number): number {
    return 23 + value;
  }
}

class RaisingBase {
  static get(value: number): number {
    if (value === 1) throw new RangeError("value");
    return 7 + value;
  }
}

namespace Holder {
  export class Actual {
    static get(): number {
      return 7;
    }
  }

  export class Raising extends RaisingBase {}
}

const key = "get";
const qualified: typeof A = Holder.Actual;
const same: typeof Holder.Actual = Holder.Actual;
const wide: typeof Wide = Holder.Actual;
const raising: typeof Quiet = Holder.Raising;

namespace Subject {
  declare const key: "get";

  export function read(): number {
    return qualified?.[key]() ?? -1;
  }

  export function matching(): number {
    return same?.[key]() ?? -1;
  }

  export function narrower(): number | string {
    return wide?.[key]() ?? -1;
  }

  export function inherited(value: number): number {
    return raising?.[key](value) ?? -2;
  }
}

export function subject(): number {
  return Subject.read();
}

export function control(): number {
  return Holder.Actual.get();
}

export function matchingAnnotation(): number {
  return Subject.matching();
}

export function narrowerResult(): number {
  const result = Subject.narrower();
  return typeof result === "number" ? result : -1;
}

export function inheritedRaising(): number {
  try {
    return Subject.inherited(1);
  } catch {
    return Subject.inherited(0);
  }
}

export function inheritedRaisingControl(): number {
  try {
    return Holder.Raising.get(1);
  } catch {
    return Holder.Raising.get(0);
  }
}
