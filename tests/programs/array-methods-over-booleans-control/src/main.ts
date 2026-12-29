// The control of `array-methods-over-booleans`: the same program over a
// `number[]`, whose slots are the doubles every helper once assumed.

const bit = (n: number): number => n & 1;

export function ends(seed: number): string {
  const xs: number[] = [];
  const pushed = xs.push(bit(seed), bit(seed >> 1), bit(seed >> 2));
  const front = xs.unshift(bit(seed >> 3), bit(seed >> 4));
  const last = xs.pop();
  const first = xs.shift();
  const empty: number[] = [];
  return `${pushed} ${front} ${last} ${first} ${empty.pop()} ${empty.shift()} ${xs.length} ${xs.join("|")}`;
}

export function searches(seed: number): string {
  const xs = [bit(seed), bit(seed >> 1), bit(seed >> 2), bit(seed >> 3)];
  return `${xs.indexOf(1)} ${xs.lastIndexOf(1)} ${xs.includes(0)} ${xs.at(-1)} ${xs.at(9)}`;
}

export function copies(seed: number): string {
  const xs = [bit(seed), bit(seed >> 1), bit(seed >> 2), bit(seed >> 3)];
  const cut = xs.slice(1, 3);
  const joined = xs.concat(cut);
  const spread = [...cut, bit(seed >> 5), ...xs];
  const back = xs.toReversed();
  return `${cut} ${joined} ${spread} ${back} ${xs}`;
}

export function inPlace(seed: number): string {
  const xs = [bit(seed), bit(seed >> 1), bit(seed >> 2), bit(seed >> 3), bit(seed >> 4)];
  const gone = xs.splice(1, 2);
  xs.push(...gone);
  xs.reverse();
  xs.length = 3;
  return `${gone.join()} ${xs.toString()}`;
}

export function walks(seed: number): string {
  const xs = [bit(seed), bit(seed >> 1), bit(seed >> 2), bit(seed >> 3)];
  const kept = xs.filter((x, at) => x === 1 || at === 2);
  const flipped = xs.map((x) => 1 - x);
  const found = xs.find((x) => x === 1);
  const count = xs.reduce((sum, x) => (x === 1 ? sum + 1 : sum), 0);
  return `${kept} ${flipped} ${found} ${xs.findLast((x) => x === 0)} ${count} ${xs.some((x) => x === 1)}`;
}
