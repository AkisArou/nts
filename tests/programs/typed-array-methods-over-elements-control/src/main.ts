// The calls of `typed-array-methods-over-elements` on a `number[]`.

export function walks(seed: number): string {
  const bytes = [seed, seed + 1, 250, 7];
  const seen: string[] = [];
  bytes.forEach((value, index, owner) => {
    seen.push(`${index}:${value + 1}:${owner === bytes}`);
  });
  const total = bytes.reduce((sum, value) => sum + value, 0);
  const joined = bytes.reduceRight<string>((text, value) => `${text}${value};`, "");
  return `${seen} ${total} ${joined} ${bytes.some((value) => value > 249)} ${bytes.every((value) => value > 249)}`;
}

export function results(seed: number): string {
  const bytes = [seed, 200, 100, 3];
  const mapped = bytes.map((value) => value * 2 + 0.5);
  const kept = bytes.filter((value) => value > 99);
  return `${mapped.join()} ${kept.join()} ${kept.length}`;
}

export function finds(seed: number): string {
  const shorts = [seed, -5, 9, -5];
  return `${shorts.find((value) => value < 0)} ${shorts.findIndex((value) => value === -5)} ${shorts.indexOf(-5, 2)} ${shorts.at(-1)} ${shorts.at(4)}`;
}

export function orders(seed: number): string {
  const ints = [seed, 5, -3, 70000];
  const back = ints.toReversed();
  ints.reverse();
  const down = ints.toSorted((a, b) => b - a);
  ints.sort((a, b) => a - b);
  return `${back.join()} ${down.join()} ${ints.join()}`;
}

export function writesDuringAWalk(seed: number): string {
  const ints = [seed, 2, 3, 4];
  const mapped = ints.map((value, index) => {
    if (index === 0) {
      ints[1] = 20;
    }
    return value + 1;
  });
  return `${mapped.join()} ${ints.join()}`;
}

export function iterators(seed: number): string {
  const shorts = [seed, 40000, 3];
  const parts: string[] = [];
  for (const key of shorts.keys()) {
    parts.push(`${key}`);
  }
  for (const [index, value] of shorts.entries()) {
    parts.push(`${index}=${value}`);
  }
  return parts.join();
}
