// expect: nothing refused -- FIXED, kept as a guard
//
// Multiplication converts the empty object to NaN. This used to read the
// object's pointer as a double. Found by test262's asi/S7.9_A10_T1, T3 and T5.
// The control in outcomes/a-number-times-the-value-an-object-converts-to
// multiplies by NaN directly.
// @ts-expect-error -- an object is converted to a number by `*`
const product = 1 * {};
if (!Number.isNaN(product)) throw new Error("1 * {}");
