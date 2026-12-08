// expect: regular expression literal flag `u`
// The two expressions differ only in Unicode decoding mode.
export function controlLiteral(value: string): boolean {
  return /a/.test(value);
}
export function subjectLiteral(value: string): boolean {
  return /a/u.test(value);
}
