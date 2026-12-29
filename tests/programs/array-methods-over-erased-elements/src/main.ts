// Every method that moves, searches, copies or sorts elements, over arrays
// whose slots are tagged values: `(number | string)[]` and `unknown[]`. Strings
// are built, not literal, so a search that compared pointers would miss them,
// and each copy counts them. The control is the same program over a `string[]`.

type Item = number | string;

const item = (n: number): Item => ((n & 1) === 1 ? `s${n & 7}` : n & 7);

export function ends(seed: number): string {
  const xs: Item[] = [];
  const pushed = xs.push(item(seed), item(seed >> 1), item(seed >> 2));
  const front = xs.unshift(item(seed >> 3), item(seed >> 4));
  const last = xs.pop();
  const first = xs.shift();
  const empty: Item[] = [];
  return `${pushed} ${front} ${last} ${first} ${empty.pop()} ${empty.shift()} ${xs.length} ${xs.join("|")}`;
}

export function searches(seed: number): string {
  const xs = [item(seed), item(seed >> 1), item(seed >> 2), item(seed >> 1)];
  const needle = item(seed >> 1);
  return `${xs.indexOf(needle)} ${xs.lastIndexOf(needle)} ${xs.includes(needle)} ${xs.includes("none")} ${xs.at(-1)} ${xs.at(9)}`;
}

export function copies(seed: number): string {
  const xs = [item(seed), item(seed >> 1), item(seed >> 2), item(seed >> 3)];
  const cut = xs.slice(1, 3);
  const joined = xs.concat(cut);
  const spread = [...cut, item(seed >> 5), ...xs];
  const back = xs.toReversed();
  return `${cut} ${joined} ${spread} ${back} ${xs}`;
}

export function inPlace(seed: number): string {
  const xs = [item(seed), item(seed >> 1), item(seed >> 2), item(seed >> 3), item(seed >> 4)];
  const gone = xs.splice(1, 2);
  xs.push(...gone);
  xs.reverse();
  xs.length = 3;
  const filled = xs.slice().fill(item(seed >> 5));
  return `${gone.join()} ${xs.toString()} ${filled.join("-")}`;
}

export function walks(seed: number): string {
  const xs = [item(seed), item(seed >> 1), item(seed >> 2), item(seed >> 3)];
  const kept = xs.filter((x, at) => `${x}`.length > 1 || at === 2);
  const longer = xs.map((x) => `${x}!`);
  const found = xs.find((x) => `${x}`.length > 1);
  const total = xs.reduce<number>((sum, x) => sum + `${x}`.length, 0);
  let seen = "";
  xs.forEach((x) => {
    seen += `${x}`;
  });
  return `${kept} ${longer} ${found} ${total} ${seen} ${xs.every((x) => `${x}`.length > 0)}`;
}

export function sorted(seed: number): string {
  const xs = [item(seed), item(seed >> 1), item(seed >> 2), item(seed >> 3), item(seed >> 4)];
  const text = (x: Item): string => `${x}`;
  const copy = xs.toSorted((a, b) => (text(a) < text(b) ? -1 : text(a) > text(b) ? 1 : 0));
  xs.sort((a, b) => text(b).length - text(a).length);
  return `${copy} ${xs}`;
}

export function nan(seed: number): string {
  const xs: unknown[] = [seed / 0 - seed / 0, null, undefined, -0, { held: seed }];
  return `${xs.indexOf(NaN)} ${xs.includes(NaN)} ${xs.lastIndexOf(null)} ${xs.indexOf(undefined)} ${xs.indexOf(0)} ${xs.includes({ held: seed })} ${xs.indexOf(xs[4])}`;
}
