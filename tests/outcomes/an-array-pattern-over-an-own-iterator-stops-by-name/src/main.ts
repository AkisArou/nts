// An array pattern that names an element, over a value typed `any` holding an
// object literal with its own `[Symbol.iterator]`. node steps it once, reads
// the element and closes it: value=1 and closed=1.
//
// It once stopped by name at run time, when such an object arrived: the
// implicit-call analysis did not know which user code the step reaches. The
// pattern takes the plan `for…of` has, and this guards the agreement.
//
// The one-change control is `control`: the same `first` handed a generator,
// which is stepped once and closed.
let closes = 0;

const own = {
  [Symbol.iterator]() {
    return {
      next() {
        return { value: 1, done: false };
      },
      return() {
        closes = closes + 1;
        return { value: 0, done: true };
      },
    };
  },
};

function* counted(): Generator<number, void, unknown> {
  try {
    yield 1;
    yield 2;
  } finally {
    closes = closes + 1;
  }
}

function first([a]: any): string {
  return String(a);
}

observe("control", first(counted()));
observe("closed", String(closes));
observe("value", first(own));
observe("own closed", String(closes));
done();
