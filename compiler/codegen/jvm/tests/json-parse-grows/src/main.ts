// The input list grows through `push`. The typed JSON parser's tape stays
// fixed, so the JVM uses the bare `double[]` overload. Run by `execute.rs`.
interface Row {
  id: number;
  tags: string[];
  inner: { ok: boolean };
}

export function report(n: number): number {
  const texts: string[] = [];
  texts.push('{"id":1,"tags":["a","b"],"inner":{"ok":true}}');
  texts.push('{"id":1,"tags":["a",3],"inner":{"ok":true}}');
  texts.push('{"id":1,"tags":[],"inner":{}}');
  texts.push('{"id":1,"tags":[] "inner":{}}');
  // An escaped key, which the key read decodes before it compares.
  texts.push('{"i\\u0064":2,"tags":["\\u00e9"],"inner":{"ok":false}}');
  try {
    const row = JSON.parse(texts[n]) as Row;
    console.log("parsed " + row.id + " " + row.tags.join(",") + " " + row.inner.ok);
  } catch (error) {
    if (error instanceof TypeError) console.log("TypeError: " + error.message);
    else if (error instanceof SyntaxError) console.log("SyntaxError: " + error.message);
    else console.log("other");
  }
  return n;
}
