// `r.hasOwnProperty("read")` where `r` is typed as an interface whose `read`
// is a **method signature**.
//
// The answer is a fact about the *value*: an object literal's method is an own
// property (`true`), a class's is on the prototype (`false`), and a value
// typed `Reader` may be either. The type cannot say which, so the object's
// layout is asked at run time.
//
// `tests/programs/an-object-literal-method-that-captures` (`enumerated`) guards
// the literal answer where the type is the literal's own;
// `tests/programs/a-method-on-an-object-literal` the class one.

interface Reader {
  read(): number;
}

class Fixed implements Reader {
  read(): number {
    return 5;
  }
}

function pick(n: number): Reader {
  if (n > 0) {
    return new Fixed();
  }
  return {
    read(): number {
      return 1;
    },
  };
}

export function ownership(n: number): boolean {
  return pick(n).hasOwnProperty("read");
}
