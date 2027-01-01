export function regexps(n: number): number {
  const pattern = /a\/b/gi;
  pattern.lastIndex = n | 0;
  console.log(pattern, { pattern });
  console.log("%o", pattern);
  return n;
}

export function regexpsControl(n: number): number {
  const text = "/a\\/b/gi";
  console.log(text, "{ pattern: " + text + " }");
  console.log(text + " { [lastIndex]: " + String(n | 0) + " }");
  return n;
}
