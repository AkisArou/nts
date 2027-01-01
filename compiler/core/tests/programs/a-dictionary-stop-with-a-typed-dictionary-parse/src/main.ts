interface P {
  x: number;
}

export function parsed(text: string): unknown {
  const typed: Record<string, number> = JSON.parse(text);
  return typed;
}

export function read(value: any): number {
  return (value as P).x;
}
