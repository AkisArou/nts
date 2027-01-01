// The same loop with the finally block removed.

async function step(n: number, label: string): Promise<string> {
  if (n < 0) throw new Error(label);
  return label + n;
}

export async function awaitInEveryPart(n: number): Promise<string> {
  let s = "";
  for (let i = 0; i < 3; ++i) {
    try {
      try {
        s += await step(n + i, "try");
      } catch (error) {
        s += (error as Error).message;
        s += await step(n + i + 1, "catch");
      }
    } catch (error) {
      s += "!" + (error as Error).message;
    }
  }
  return s;
}
