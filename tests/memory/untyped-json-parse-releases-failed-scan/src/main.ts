// A late syntax error leaves a tape containing nested strings and containers.
// A valid closing delimiter is the control and builds the value from the tape.
function attempt(n: number, valid: boolean): number {
  const prefix = '{"data":[{"text":"value ' + n + '","detail":[0,1]}],"tail":';
  const input = prefix + (valid ? 'null}' : 'null,}');
  try {
    const value: unknown = JSON.parse(input);
    return typeof value === "object" && value !== null ? 1 : 0;
  } catch (error: unknown) {
    return error instanceof SyntaxError ? 10 : 0;
  }
}

export function work(n: number): number {
  let total = 0;
  for (let i = 0; i < 6; i++) {
    total += attempt(n + i, i % 2 === 0);
  }
  return total;
}
