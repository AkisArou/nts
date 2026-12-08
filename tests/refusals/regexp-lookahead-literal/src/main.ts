// expect: a lookahead assertion in a regular expression literal
export function control(value: string): boolean {
  return /a/.test(value);
}

export function subject(value: string): boolean {
  return /(?=a)a/.test(value);
}
