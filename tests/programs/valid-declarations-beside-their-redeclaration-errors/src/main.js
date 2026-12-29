// The control for the redeclaration early errors nts reports in a JS file
// (TS2481, TS2813, TS2814, `compiler/frontend-ts/src/early_errors.rs`): each
// declaration here sits one step from one of them and is valid, so node runs
// it and nts must compile it.

/** A `var` beside a lexical name of another scope. @param {number} n @returns {number} */
export function shadowed(n) {
  {
    let x = n;
    n = x + 1;
  }
  var x = n * 2;
  return x;
}

/** A function and a class of different names; a `var` and a function of one name. @param {number} n @returns {number} */
export function apart(n) {
  function make() {
    return n + 1;
  }
  class Made {
    /** @param {number} k */
    constructor(k) {
      this.k = k;
    }
    /** @returns {number} */
    value() {
      return this.k + 2;
    }
  }
  var twice = make() + new Made(n).value();
  return twice;
}
