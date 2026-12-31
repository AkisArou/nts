function separators(): string[] {
  const narrow = "abcdefghijklmnopqrstuvwxyz012345678é";
  const wide = "一二三四五六七八九十天地玄黃宇宙洪荒日月盈昃辰宿列張";
  const result = [""];
  for (let length = 1; length <= narrow.length; length++) {
    result.push(narrow.slice(-length));
    if (length <= wide.length) result.push(wide.slice(-length));
  }
  return result;
}

export function stringArrays(): string {
  const empty: string[] = [];
  const single = ["é"];
  const narrow = ["é", "right"];
  const mixed = ["é", "中"];
  const three = ["é", "中", "right"];
  let text = "";
  for (const sep of separators()) {
    text += "[" + empty.join(sep) + "][" + single.join(sep) + "]";
    text += "[" + narrow.join(sep) + "][" + mixed.join(sep) + "]";
    text += "[" + three.join(sep) + "]";
  }
  return text;
}

export function absentSlots(): string {
  const first: (string | null)[] = [null, "中"];
  const last: (string | undefined)[] = ["é", undefined];
  const erased: (string | number | null | undefined)[] = [null, 12, undefined, "中"];
  let text = "";
  for (const sep of separators()) {
    text += "[" + first.join(sep) + "][" + last.join(sep) + "]";
    text += "[" + erased.join(sep) + "]";
  }
  return text;
}

export function numberArrays(): string {
  const empty: number[] = [];
  const single = [-7];
  const pair = [-7, 0.125];
  let text = "";
  for (const sep of separators()) {
    text += "[" + empty.join(sep) + "][" + single.join(sep) + "]";
    text += "[" + pair.join(sep) + "]";
  }
  return text;
}

export function typedViews(): string {
  const empty = new Int16Array(0);
  const single = new Int16Array(1);
  single[0] = -7;
  const pair = new Int16Array(2);
  pair[0] = -7;
  pair[1] = 128;
  let text = "";
  for (const sep of separators()) {
    text += "[" + empty.join(sep) + "][" + single.join(sep) + "]";
    text += "[" + pair.join(sep) + "]";
  }
  return text;
}
