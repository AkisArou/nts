// The control for `tests/programs/a-derived-constructor-returning-a-primitive`:
// the same constructors in classes that extend nothing, where `[[Construct]]`
// ignores a result that is not an object and `new` answers the instance, so
// nothing throws.

class ReturnsANumber {
  constructor() {
    this.made = 1;
    return 0;
  }
}

class ReturnsABoolean {
  constructor() {
    this.made = 1;
    return true;
  }
}

let cleaned = 0;

class ReturnsInsideATry {
  constructor() {
    this.made = 1;
    try {
      return 1;
    } catch (e) {
      return;
    } finally {
      cleaned += 1;
    }
  }
}

class ReturnsBeforeSuper {
  constructor() {
    try {
      return 2;
    } catch (e) {
      this.made = 2;
    }
  }
}

/** @param {() => unknown} f @returns {number} */
function thrown(f) {
  try {
    f();
    return 0;
  } catch (e) {
    return e instanceof TypeError ? 1 : 2;
  }
}

/** @param {number} n @returns {number} */
export function constructions(n) {
  cleaned = 0;
  return (
    thrown(() => new ReturnsANumber()) +
    10 * thrown(() => new ReturnsABoolean()) +
    100 * thrown(() => new ReturnsInsideATry()) +
    1000 * thrown(() => new ReturnsBeforeSuper()) +
    10000 * cleaned +
    n
  );
}
