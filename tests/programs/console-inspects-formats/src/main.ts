export function written(): number {
  console.log("%s %d %i %f %j %o %O %c%%", "text", "2", "3px", "4.5px", { value: 1 }, { a: 2 }, [3], "color:red");
  return 0;
}

export function writtenControl(): number {
  console.log('text 2 3 4.5 {"value":1} { a: 2 } [ 3 ] %');
  return 0;
}

function format(format: string, word: string): void {
  console.log(format, word);
}

export function runtime(): number {
  format("%O|%%", "word");
  console.log("%o", "word");
  format("%j|%s|%%", "word");
  format("plain", "word");
  format("%d", "12");
  format("%%a", "trailing");
  return 0;
}

export function runtimeControl(): number {
  console.log("'word'|%");
  console.log("'word'");
  console.log('"word"|%s|%');
  console.log("plain word");
  console.log("12");
  console.log("%a trailing");
  return 0;
}
