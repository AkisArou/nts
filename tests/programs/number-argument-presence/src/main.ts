export function omitted(): number {
  return 1 / Number();
}

export function omittedControl(): number {
  return 1 / Number("0");
}

export function alias(): string {
  const convert = Number;
  return convert() + ":" + convert(undefined);
}

export function aliasControl(): string {
  return Number("0") + ":" + Number(undefined);
}

export function callback(): string {
  return [" 5 ", "0x10", "bad"].map(Number).join(":");
}

export function callbackControl(): string {
  return [" 5 ", "0x10", "bad"].map(value => Number(value)).join(":");
}
