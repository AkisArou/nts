// The control for the class-element early errors nts reports in a JS file
// (TS18011, TS2392, TS2804, TS18064, TS18037, TS2660,
// `compiler/frontend-ts/src/early_errors.rs`): each form here sits one step
// from one of them and is valid, so node runs it and nts must compile it.
// `delete` of a class field itself is in the front end's own test
// (`valid_plain_javascript_beside_an_early_error_draws_none`), since lowering
// does not take it yet.

class Base {
  /** @returns {string} */
  name() {
    return "base";
  }
}

class Counter extends Base {
  #count = 0;
  static #made = 0;
  /** @type {{ spare?: number }} */
  held = { spare: 1 };

  /** One constructor; `super` in a method of a derived class. */
  constructor() {
    super();
    Counter.#made += 1;
  }

  /** @param {number} n @returns {number} */
  add(n) {
    this.#count += n;
    return this.#count;
  }

  /** `delete` of a public property, never a private one. @returns {boolean} */
  dropSpare() {
    return delete this.held.spare;
  }

  /** @returns {string} */
  name() {
    return `counter of ${super.name()}`;
  }

  /** @param {object} other @returns {boolean} */
  static owns(other) {
    return #count in other;
  }

  /** @returns {number} */
  static made() {
    return Counter.#made;
  }
}

/** @param {number} n @returns {string} */
export function counted(n) {
  const counter = new Counter();
  const total = counter.add(n) + counter.add(1);
  return `${total} ${counter.dropSpare()} ${counter.name()} ${Counter.owns(counter)} ${Counter.owns({})} ${Counter.made()}`;
}
