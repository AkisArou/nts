class Subject {
  marker: number;
  constructor(n: number, x = {
    marker: 4,
    get read(): number {
      if (false) return n;
      return 7;
    },
  }) {
    this.marker = x.marker + x.read;
  }
}

class Control {
  marker: number;
  constructor(n: number, x = {
    marker: 4,
    get read(): number {
      if (false) return 7;
      return 7;
    },
  }) {
    this.marker = x.marker + x.read;
  }
}

class ConstantSubject {
  marker: number;
  constructor(n: number, x = {
    marker: 4,
    get read(): number {
      const disabled = false;
      if (disabled && n > 0) return n;
      return disabled ? n : 7;
    },
  }) {
    this.marker = x.marker + x.read;
  }
}

class NestedArrow {
  marker: number;
  constructor(n: number, x = {
    marker: 4,
    get read(): number {
      const read = () => {
        if (false) return n;
        return 7;
      };
      return read();
    },
  }) {
    this.marker = x.marker + x.read;
  }
}

export function dead(n: number): number { return new Subject(n).marker; }
export function control(n: number): number { return new Control(n).marker; }
export function constantDead(n: number): number { return new ConstantSubject(n).marker; }
export function nestedArrow(n: number): number { return new NestedArrow(n).marker; }

export function live(n: number): number {
  const x = {
    marker: 4,
    get read(): number {
      if (true) return n;
      return 7;
    },
  };
  n += 3;
  return x.marker + x.read;
}

export function conditionThrows(n: number): number {
  try {
    // @ts-ignore The read must still throw when the compiler knows the branch.
    if (flag) return n;
    const flag = false;
    return 17;
  } catch (error) {
    return error instanceof ReferenceError ? 11 : 13;
  }
}
