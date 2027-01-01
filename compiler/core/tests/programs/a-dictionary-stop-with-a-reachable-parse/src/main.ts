interface P {
  x: number;
}

export function parsed(text: string): any {
  return JSON.parse(text);
}

export function read(value: any): number {
  return (value as P).x;
}
