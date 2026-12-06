class A {
  static marker = 23;
}

class Wide {
  static marker: number | string = "wide";
}

class Writable {
  static marker = 29;
}

namespace Holder {
  export class Actual {
    static marker = 7;
  }

  export class Mutable {
    static marker = 7;
  }
}

const key = "marker";
const qualified: typeof A = Holder.Actual;
const same: typeof Holder.Actual = Holder.Actual;
const wide: typeof Wide = Holder.Actual;
const writable: typeof Writable = Holder.Mutable;

namespace Subject {
  declare const key: "marker";

  export function read(): number {
    return qualified[key];
  }

  export function matching(): number {
    return same[key];
  }

  export function narrower(): number | string {
    return wide[key];
  }

  export function write(): number {
    writable[key] = 11;
    const result = Holder.Mutable.marker;
    Holder.Mutable.marker = 7;
    return result;
  }
}

export function subject(): number {
  return Subject.read();
}

export function control(): number {
  return Holder.Actual.marker;
}

export function matchingAnnotation(): number {
  return Subject.matching();
}

export function narrowerField(): number {
  const result = Subject.narrower();
  return typeof result === "number" ? result : -1;
}

export function writeThroughAnnotation(): number {
  return Subject.write();
}
