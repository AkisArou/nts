// A cursor over Node's util.format grammar. Only a recognized directive
// consumes a value, while %% is expanded even after the last operand.
class FormatScan {
  source: string;
  index = 0;
  chunk = "";

  constructor(source: string) {
    this.source = source;
  }
}

export function formatScan(source: string): FormatScan {
  return new FormatScan(source);
}

export function formatStep(scan: FormatScan, hasOperand: boolean): number {
  const format = scan.source;
  let start = scan.index;
  let chunk = "";
  for (let at = start; at + 1 < format.length; at++) {
    if (format.charCodeAt(at) !== 37) continue;
    const letter = format.charAt(at + 1);
    if (letter === "%") {
      chunk += format.slice(start, at + 1);
      start = at + 2;
    } else if (hasOperand && "sdifjoOc".includes(letter)) {
      scan.chunk = chunk + format.slice(start, at);
      scan.index = at + 2;
      return format.charCodeAt(at + 1);
    }
    at++;
  }
  scan.chunk = chunk + format.slice(start);
  scan.index = format.length;
  return 0;
}

export function formatChunk(scan: FormatScan): string {
  return scan.chunk;
}
