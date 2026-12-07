// The core test `chain_links` pins the copies that build the results.
// `templates` and `joined` have finite chains. `kept` stores the pair in
// an array. `moved` starts with an owned case-conversion result whose
// storage fits that result, so the subsequent chain builds one exact copy.

const NAMES = ["ada", "grace", "edsger", "barbara", "ken", "dennis", "niklaus", "tony"];
const TAGS = ["x", "yy", "zzz", "", "a-tag-long-enough-to-outgrow-the-room", "u", "tt", "s"];

function hash(text: string, into: number): number {
  let h = into;
  for (let i = 0; i < text.length; i++) {
    h = (Math.imul(h, 31) + text.charCodeAt(i)) | 0;
  }
  return h;
}

export function templates(seed: number): number {
  const base = seed | 0;
  let h = 7;
  for (let i = 0; i < 64; i++) {
    const j = (base + i) & 63;
    const text = `${NAMES[j & 7]!}:${(i * 7919 + base) | 0},${TAGS[j >> 3]!}`;
    h = hash(text, h);
  }
  return h;
}

export function joined(seed: number): number {
  const parts: string[] = [];
  const count = 24 + ((seed | 0) & 15);
  for (let i = 0; i < count; i++) {
    parts.push(NAMES[i & 7]! + String(i));
  }
  const out = "{" + parts.join(",") + "}";
  return hash(out, out.length);
}

export function kept(seed: number): number {
  const keys: string[] = [];
  for (let i = 0; i < 16; i++) {
    keys.push(NAMES[((seed | 0) + i) & 7]! + ":");
  }
  return hash(keys.join("|"), keys.length);
}

export function moved(seed: number): number {
  let h = 3;
  for (let i = 0; i < 16; i++) {
    const made = NAMES[((seed | 0) + i) & 7]!.toUpperCase();
    const text = made + ":" + TAGS[i & 7]!;
    h = hash(text, h);
  }
  return h;
}
