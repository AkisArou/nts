// The inlined callback stores the next value through the captured cell.
export function captured(prefix: string, count: number): string {
  let out = prefix;
  for (let i = 0; i < count && i < 6; i++) {
    [i].forEach((value) => {
      out += "[" + String(value) + "]";
    });
  }
  return out;
}

// Each iteration reads the accumulator separately before going round again.
export function observed(prefix: string, count: number): string {
  let out = prefix;
  const observe = (): number => out.length;
  let total = 0;
  for (let i = 0; i < count && i < 6; i++) {
    out += "[" + String(i) + "]";
    total += observe();
  }
  return out + ":" + String(total);
}

// A read of the previous string after the append must still see that value.
export function oldAlias(prefix: string, count: number): string {
  let out = prefix;
  let previous = "";
  for (let i = 0; i < count && i < 6; i++) {
    [i].forEach((value) => {
      const old = out;
      out += "[" + String(value) + "]";
      const readOld = (): string => old;
      previous = readOld();
    });
  }
  return previous + ":" + out;
}

export function recreated(prefix: string, count: number): string {
  for (let i = 0; i < count && i < 6; i++) {
    let word = prefix;
    const piece = (): number => word.length + i;
    word += "[" + String(piece()) + "]";
    // On the back edge, the next access follows a new cell allocation.
    if (i + 1 >= count || i === 5) return word;
  }
  return "";
}
