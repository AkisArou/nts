// Every method that moves, searches or copies elements, over a `boolean[]`,
// whose slots are one byte: a helper compiled for doubles would read eight of
// them as one. The control is the same program over a `number[]`.

const bit = (n: number): boolean => (n & 1) === 1;

export function ends(seed: number): string {
  const xs: boolean[] = [];
  const pushed = xs.push(bit(seed), bit(seed >> 1), bit(seed >> 2));
  const front = xs.unshift(bit(seed >> 3), bit(seed >> 4));
  const last = xs.pop();
  const first = xs.shift();
  const empty: boolean[] = [];
  return `${pushed} ${front} ${last} ${first} ${empty.pop()} ${empty.shift()} ${xs.length} ${xs.join("|")}`;
}

export function searches(seed: number): string {
  const xs = [bit(seed), bit(seed >> 1), bit(seed >> 2), bit(seed >> 3)];
  return `${xs.indexOf(true)} ${xs.lastIndexOf(true)} ${xs.includes(false)} ${xs.at(-1)} ${xs.at(9)}`;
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
  const kept = xs.filter((x, at) => x || at === 2);
  const flipped = xs.map((x) => !x);
  const found = xs.find((x) => x);
  const count = xs.reduce((sum, x) => (x ? sum + 1 : sum), 0);
  return `${kept} ${flipped} ${found} ${xs.findLast((x) => !x)} ${count} ${xs.some((x) => x)}`;
}
