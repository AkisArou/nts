// Rejection can enter the catch or finally before the awaiting block's
// ordinary successor. The string-length guard in the catch still
// precedes the finally when the catch's own await rejects.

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
      } finally {
        s += await step(n + i + 2, "finally");
      }
    } catch (error) {
      s += "!" + (error as Error).message;
    }
  }
  return s;
}
