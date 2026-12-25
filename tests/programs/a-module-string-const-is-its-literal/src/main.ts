// A module `const` initialized by a string literal is that literal at every
// read: its length, width and data are the literal's. A narrow literal and a
// wide one (the control differs only in `Ω`) each prefix numbers in a loop,
// and an exported one is still published for readers outside the module.
// expect-ir: all: no global.get in narrow
// expect-ir: all: no global.get in wide
// expect-ir: all: no global.get in published
const NARROW = "Café naïve ";
const WIDE = "Ωmega naïve ";
export const PUBLISHED = "published ";

function prefixed(prefix: string, seed: number): string {
  const base = prefix + String(seed | 0);
  let out = "";
  for (let i = 0; i < 16; i++) {
    const s = base + String(i);
    out += s.charCodeAt(s.length - 1) + ":" + s.length + ",";
  }
  return out + base;
}

export function narrow(seed: number): string {
  return prefixed(NARROW, seed) + NARROW.length;
}

export function wide(seed: number): string {
  return prefixed(WIDE, seed) + WIDE.charCodeAt(0);
}

export function published(seed: number): string {
  return PUBLISHED + seed;
}
