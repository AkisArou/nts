function pick(a: number, b: number): number {
  const label = String(a);
  const sa = String(b);
  let bad: string;
  if (a < 0) bad = sa;
  else if (b < 0) bad = "second " + b + " and " + b * 3 + "!";
  else return 100;
  throw new TypeError("negative " + label + " with " + bad);
}

// Reusing sa on both cold paths removes the second message producer.
function pickControl(a: number, b: number): number {
  const label = String(a);
  const sa = String(b);
  let bad: string;
  if (a < 0) bad = sa;
  else if (b < 0) bad = sa;
  else return 100;
  throw new TypeError("negative " + label + " with " + bad);
}

export function sharedColdBlock(a: number, b: number): string {
  try {
    return String(pick(a, b));
  } catch (error) {
    return error instanceof TypeError ? error.message : "unexpected exception";
  }
}

export function sameMessageControl(a: number, b: number): string {
  try {
    return String(pickControl(a, b));
  } catch (error) {
    return error instanceof TypeError ? error.message : "unexpected exception";
  }
}
