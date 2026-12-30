class Argument {
  seen = 0;
  read(n: number): boolean {
    this.seen = 17 + n;
    return false;
  }
}

export function wrapperCondition(n: number): number {
  const args = new Argument();
  if (new Boolean(args.read(n))) return args.seen;
  return -1;
}

export function wrapperConditionControl(n: number): number {
  const args = new Argument();
  if (Boolean(args.read(n))) return args.seen;
  return -1;
}

export function wrapperConversions(n: number): string {
  const number: any = new Number(n);
  const text: any = new String("7");
  const flag: any = new Boolean(false);
  return `${number + 1}:${text + 1}:${flag + 1}:${String(flag)}:${Number(text)}`;
}

export function wrapperConversionsControl(n: number): string {
  const number = Number(n);
  const text = String("7");
  const flag = Boolean(false);
  return `${number + 1}:${text + 1}:${Number(flag) + 1}:${String(flag)}:${Number(text)}`;
}

export function wrapperIdentity(n: number): boolean {
  const first: any = new Number(n);
  const second: any = new Number(n);
  return first === first && first !== second && first == n;
}

export function wrapperIdentityControl(n: number): boolean {
  const first = Number(n);
  const second = Number(n);
  return first === first && first !== second && first == n;
}

export function stringWrapperRejectsSymbol(n: number): string {
  const symbol = Symbol("wrapped");
  try { return new String(symbol as any).valueOf(); } catch { return "caught" + n; }
}

export function stringCallAcceptsSymbol(n: number): string {
  const symbol = Symbol("wrapped");
  try { return String(symbol); } catch { return "caught" + n; }
}

export function primitiveWithWrapperAnnotation(n: number): string {
  const number: Number = n;
  return String(number) + ":" + Number(number);
}

export function primitiveWithWrapperAnnotationControl(n: number): string {
  const number: number = n;
  return String(number) + ":" + Number(number);
}

export function objectCallWrapsNumber(n: number): boolean {
  const value: any = Object(n);
  return value == n && value !== n && value === value;
}

export function objectCallWrapsNumberControl(n: number): boolean {
  const value: any = new Number(n);
  return value == n && value !== n && value === value;
}
