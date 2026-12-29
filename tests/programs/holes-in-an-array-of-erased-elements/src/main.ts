// A hole is absent, and not a stored `undefined`: what asks whether an index
// exists answers no, a walk passes over it, `map` keeps it, and a read of it is
// `undefined` which, stored again, is an element. Over arrays whose slots are
// tagged values, where a hole has a mark of its own. The control writes
// `undefined` where this leaves the hole.

const parts = (seed: number) => [seed & 7, , `s${seed & 3}`, , undefined];

export function present(seed: number): string {
  const xs = parts(seed);
  let there = "";
  for (let i = 0; i < 7; i++) {
    there += i in xs ? "1" : "0";
  }
  return `${there} ${Object.hasOwn(xs, 1)} ${Object.hasOwn(xs, 4)} ${xs.length} ${xs[1] === undefined}`;
}

export function walked(seed: number): string {
  const xs = parts(seed);
  let seen = "";
  xs.forEach((x, at) => {
    seen += `${at}:${x} `;
  });
  const kept = xs.filter(() => true);
  const some = xs.some((x) => x === undefined && seed < 0);
  const every = [, seed & 1].every((x) => x !== undefined);
  const folded = xs.reduce((sum: string, x) => `${sum}/${x}`, "");
  const unseeded = xs.reduce((sum, x) => `${sum}+${x}`);
  return `${seen}${kept.length} ${1 in kept} ${some} ${every} ${folded} ${unseeded} ${xs.findIndex((x) => x === undefined)}`;
}

export function mapped(seed: number): string {
  const xs = parts(seed);
  let calls = 0;
  const ys = xs.map((x, at): number | string => {
    calls++;
    return at === 0 ? `${x}` : at;
  });
  return `${calls} ${ys.length} ${0 in ys} ${1 in ys} ${2 in ys} ${3 in ys} ${4 in ys} ${ys.join("|")}`;
}

export function searched(seed: number): string {
  const only = [seed & 7, , "x"];
  return `${only.indexOf(undefined)} ${only.lastIndexOf(undefined)} ${only.includes(undefined)} ${parts(seed).indexOf(undefined)} ${only.join("-")}`;
}

export function moved(seed: number): string {
  const xs = parts(seed);
  const cut = xs.slice(1, 3);
  const joined = xs.concat(cut);
  const back = xs.slice().reverse();
  const spread = [...xs];
  const turned = xs.toReversed();
  return `${0 in cut} ${1 in joined} ${5 in joined} ${6 in joined} ${3 in back} ${1 in spread} ${3 in turned}`;
}

export function stored(seed: number): string {
  const xs = parts(seed);
  xs[3] = xs[1];
  const last = [seed, "y", ,];
  const popped = last.pop();
  last.push(popped);
  const front = [, seed, "z"];
  const shifted = front.shift();
  front.unshift(shifted, front.at(0));
  return `${1 in xs} ${3 in xs} ${last.length} ${2 in last} ${0 in front} ${front.length}`;
}

export function sized(seed: number): string {
  const xs: (number | string)[] = new Array(3);
  const before = `${0 in xs} ${xs.length} ${xs.join()}`;
  xs[1] = seed & 7;
  const filled: unknown[] = new Array(2).fill(seed & 1);
  return `${before} ${0 in xs} ${1 in xs} ${xs.join()} ${0 in filled} ${filled.join()}`;
}

export function grown(seed: number): string {
  const xs = parts(seed);
  xs.length = 7;
  const wide = `${xs.length} ${5 in xs} ${6 in xs} ${xs[6]} ${xs.join()}`;
  xs[5] = seed & 3;
  xs.length = 6;
  let visits = 0;
  xs.forEach(() => visits++);
  return `${wide} ${xs.length} ${5 in xs} ${visits} ${xs.pop()}`;
}
