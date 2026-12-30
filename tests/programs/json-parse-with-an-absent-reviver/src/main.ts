interface Row {
  id: number;
}

// A written absence does not replace the typed reader with a dictionary cast.
export function typedWithNoReviver(n: number): number {
  return (JSON.parse('{"id":' + (n | 0) + '}', undefined) as Row).id;
}

export function typedControl(n: number): number {
  return (JSON.parse('{"id":' + (n | 0) + '}') as Row).id;
}
