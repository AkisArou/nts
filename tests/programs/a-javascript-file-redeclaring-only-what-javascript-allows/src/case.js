// Every redeclaration here is one strict-mode JavaScript allows: the control
// for the declared-name early errors (compiler/frontend-tsrs/src/declared_names.rs),
// which must refuse none of them. The cases node refuses are the pass's own test.

/** @param {number} n @returns {number} */
export function varTwice(n) { var x = n; var x = x + 1; return x; }
/** @param {number} n @returns {number} */
export function functionThenVar(n) { function f() { return 1; } var f; return f() + n; }
/** @param {number} n @returns {number} */
export function parameterThenVar(n) { var n; return n + 2; }
/** @param {number} n @returns {number} */
export function siblingBlocks(n) { let total = 0; { let x = n; total += x; } { let x = n * 2; total += x; } return total; }
/** @param {number} n @returns {number} */
export function shadowingAVar(n) { var x = 1; { let x = n; return x + 10; } }
/** @param {number} n @returns {number} */
export function loopHeadShadowed(n) { let total = 0; for (let i = 0; i < 2; i++) { let i2 = i; { let i = n; total += i + i2; } } return total; }
/** @param {number} n @returns {number} */
export function catchParameterVar(n) { try { throw n; } catch (e) { var e = 3; return e; } }
/** @param {number} n @returns {number} */
export function casesInBlocks(n) { switch (n) { case 1: { let a = 1; return a; } default: { let a = 2; return a; } } }
