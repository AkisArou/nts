// **A derived class's constructor may return only an object or `undefined`.**
// `[[Construct]]` throws a `TypeError` for any other result once the body has
// returned, and nts ignored the result, so `new Derived()` answered the
// instance: test262's `subclass/derived-class-return-override-with-{number,
// boolean}` and `-catch` and `-catch-super`, four cases on C and four on LLVM.
// TypeScript refuses such a `return` (TS2409); unchecked JavaScript may write it.
//
// The throw comes after the body is left, so the constructor's own `catch`
// does not see it, and its `finally` has run by then.
//
// The control, `tests/programs/a-base-constructor-returning-a-primitive`,
// differs in one thing: the classes extend nothing, where the result is
// ignored and `new` answers the instance.
//
// Found by #1849's census of the test262 records.

class Base {
  constructor() {
    this.made = 1;
  }
}

class ReturnsANumber extends Base {
  constructor() {
    super();
    return 0;
  }
}

class ReturnsABoolean extends Base {
  constructor() {
    super();
    return true;
  }
}

let cleaned = 0;

class ReturnsInsideATry extends Base {
  constructor() {
    super();
    try {
      return 1;
    } catch (e) {
      return;
    } finally {
      cleaned += 1;
    }
  }
}

class ReturnsBeforeSuper extends Base {
  constructor() {
    try {
      return 2;
    } catch (e) {
      super();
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
