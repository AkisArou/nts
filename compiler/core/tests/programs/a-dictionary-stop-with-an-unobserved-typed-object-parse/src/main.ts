interface P {
  x: number;
}

export function parsed(text: string): number {
  const typed: { list: number[] } = JSON.parse(text);
  return typed.list.length;
}

export function read(value: any): number {
  return (value as P).x;
}
