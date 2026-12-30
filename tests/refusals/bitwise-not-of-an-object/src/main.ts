// expect: nothing refused -- FIXED, kept as a guard
//
// Bitwise not converts the object to a number before truncating to int32.
// Until the compiler performed that conversion, this emitted invalid C or
// refused. Found by test262's expressions/bitwise-not/S11.4.8_A3_T5.js.
const o = {};
if (~o !== -1) throw new Error("~o");
