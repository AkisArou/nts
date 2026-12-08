// expect: a conversion to string from `RegExp`
export function control(): string {
  return String("/a/");
}

export function subject(): string {
  return String(/a/);
}
