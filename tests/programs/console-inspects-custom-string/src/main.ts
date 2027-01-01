class Label {
  constructor(public value: number) {}
  toString(): string { return "label:" + String(this.value); }
}

class Plain {
  constructor(public value: number) {}
}

export function stringDirective(n: number): number {
  console.log("%s", new Label(n));
  console.log("%s", new Plain(n));
  return n;
}

export function stringDirectiveControl(n: number): number {
  console.log(new Label(n).toString());
  console.log("Plain { value: " + String(n) + " }");
  return n;
}
