/*---
description: Tailored case maps Greek and Latin letters with and without combining marks
features: [ts-unicode-locale-case, ts-strings, ts-arrays, ts-numbers]
---*/
// The Unicode 17 Greek and Latin Script ranges intersected with Letter.
// Node 26.13.0 (ICU 78.3) supplies the hashes of the UTF-16 results.
const scripts: number[][][] = [
  [
    [0x370, 0x373], [0x376, 0x377], [0x37a, 0x37d], [0x37f, 0x37f], [0x386, 0x386],
    [0x388, 0x38a], [0x38c, 0x38c], [0x38e, 0x3a1], [0x3a3, 0x3e1], [0x3f0, 0x3f5],
    [0x3f7, 0x3ff], [0x1d26, 0x1d2a], [0x1d5d, 0x1d61], [0x1d66, 0x1d6a], [0x1dbf, 0x1dbf],
    [0x1f00, 0x1f15], [0x1f18, 0x1f1d], [0x1f20, 0x1f45], [0x1f48, 0x1f4d], [0x1f50, 0x1f57],
    [0x1f59, 0x1f59], [0x1f5b, 0x1f5b], [0x1f5d, 0x1f5d], [0x1f5f, 0x1f7d], [0x1f80, 0x1fb4],
    [0x1fb6, 0x1fbc], [0x1fbe, 0x1fbe], [0x1fc2, 0x1fc4], [0x1fc6, 0x1fcc], [0x1fd0, 0x1fd3],
    [0x1fd6, 0x1fdb], [0x1fe0, 0x1fec], [0x1ff2, 0x1ff4], [0x1ff6, 0x1ffc], [0x2126, 0x2126],
    [0xab65, 0xab65],
  ],
  [
    [0x41, 0x5a], [0x61, 0x7a], [0xaa, 0xaa], [0xba, 0xba], [0xc0, 0xd6],
    [0xd8, 0xf6], [0xf8, 0x2b8], [0x2e0, 0x2e4], [0x1d00, 0x1d25], [0x1d2c, 0x1d5c],
    [0x1d62, 0x1d65], [0x1d6b, 0x1d77], [0x1d79, 0x1dbe], [0x1e00, 0x1eff], [0x2071, 0x2071],
    [0x207f, 0x207f], [0x2090, 0x209c], [0x212a, 0x212b], [0x2132, 0x2132], [0x214e, 0x214e],
    [0x2183, 0x2184], [0x2c60, 0x2c7f], [0xa722, 0xa787], [0xa78b, 0xa7dc], [0xa7f1, 0xa7ff],
    [0xab30, 0xab5a], [0xab5c, 0xab64], [0xab66, 0xab69], [0xfb00, 0xfb06], [0xff21, 0xff3a],
    [0xff41, 0xff5a], [0x10780, 0x10785], [0x10787, 0x107b0], [0x107b2, 0x107ba], [0x1df00, 0x1df1e],
    [0x1df25, 0x1df2a],
  ],
];
const locales = ["el","tr","az","lt"];
const accents = [
  "\u0300", "\u0301", "\u0307", "\u0308", "\u0313",
  "\u0323\u0307", "\u0301\u0307", "\u0344", "\u0345",
];
// Per language, lower and upper without marks, then lower and upper with marks.
const expected: number[][][] = [
  [
    [0xa906b0fd, 0x1726949d, 0xc470ab7d, 0xe316e34b],
    [0xa906b0fd, 0x2145f353, 0xc470ab7d, 0x34e15483],
    [0xa906b0fd, 0x2145f353, 0xc470ab7d, 0x34e15483],
    [0xa906b0fd, 0x2145f353, 0xc470ab7d, 0xf8f4c8ff],
  ],
  [
    [0x45d043c8, 0xf3affe3, 0xae6b0f20, 0xcfd10149],
    [0xe5ddfe22, 0x804556ae, 0xa78139c0, 0x38e4c5f8],
    [0xe5ddfe22, 0x804556ae, 0xa78139c0, 0x38e4c5f8],
    [0x3cc591d4, 0x60cb2fdc, 0x7b6b367e, 0x48c2ae7c],
  ],
];

function fold(hash: number, text: string): number {
  hash = Math.imul(hash ^ text.length, 0x01000193);
  for (let i = 0; i < text.length; i++) {
    hash = Math.imul(hash ^ text.charCodeAt(i), 0x01000193);
  }
  return hash >>> 0;
}

for (let script = 0; script < scripts.length; script++) {
  for (let language = 0; language < locales.length; language++) {
    const locale = locales[language]!;
    for (let marked = 0; marked < 2; marked++) {
      const marks = marked === 0 ? [""] : accents;
      let lower = 0x811c9dc5;
      let upper = 0x811c9dc5;
      for (const range of scripts[script]!) {
        for (let point = range[0]!; point <= range[1]!; point++) {
          const letter = String.fromCodePoint(point);
          for (const mark of marks) {
            const s = letter + mark;
            lower = fold(lower, s.toLocaleLowerCase(locale));
            upper = fold(upper, s.toLocaleUpperCase(locale));
            const context = "ά" + s + "ι";
            lower = fold(lower, context.toLocaleLowerCase(locale));
            upper = fold(upper, context.toLocaleUpperCase(locale));
          }
        }
      }
      const label = locale + " script " + script + " marks " + marked;
      assert.sameValue(lower, expected[script]![language]![2 * marked], label + " lower");
      assert.sameValue(upper, expected[script]![language]![2 * marked + 1], label + " upper");
    }
  }
}

// A long unchanged prefix, a mark run that outlives the stack staging buffer,
// and the last lane of a vector before a combining dot.
const prefix = "A".repeat(392);
assert.sameValue((prefix + "α" + "\u0345".repeat(440)).toLocaleUpperCase("el"),
                 prefix + "Α" + "Ι".repeat(440));
assert.sameValue((prefix + "Α" + "\u0345".repeat(440)).toLocaleUpperCase("en"),
                 prefix + "Α" + "Ι".repeat(440));
assert.sameValue("AAAAAAAI\u0307".toLocaleLowerCase("tr"), "aaaaaaai");
assert.sameValue("AAAAAAAI\u0307".toLocaleLowerCase("en"), "aaaaaaai\u0307");
assert.sameValue("é".repeat(440).toLocaleLowerCase("tr"), "é".repeat(440));

