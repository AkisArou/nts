// expect: emit-c --napi -> calls exports.subjectLiteral("a") === true && exports.subjectLiteral("b") === false
// control: exports.controlLiteral("a") === true && exports.controlLiteral("b") === false
//
// **FIXED, kept as a guard.** A regular expression literal with the `u` flag
// was refused ("regular expression literal flag `u`"); main 3fb8d3c5dfbf
// compiles it. The two expressions differ only in Unicode decoding mode.
export function controlLiteral(value: string): boolean {
  return /a/.test(value);
}
export function subjectLiteral(value: string): boolean {
  return /a/u.test(value);
}
