function make<T>(v: T) {
  return {
    value: v,
    say() { return 1; },
  };
}

export function readCopies(n: number, s: string): string {
  const numberBox = make(n);
  const stringBox = make(s);
  return [
    String(numberBox.value), String(numberBox["value"]),
    stringBox.value, stringBox["value"],
    Object.keys(numberBox).join(","), Object.keys(stringBox).join(","),
  ].join("|");
}
