function concatFixed(strings: TemplateStringsArray, ..._values: number[]): string {
  const joined = ["x"].concat(strings);
  return joined.join("|") + " " + String(joined.length);
}

function concatGrowing(strings: TemplateStringsArray, ..._values: number[]): string {
  const prefix = ["x"];
  prefix.push("y");
  const joined = prefix.concat(strings);
  return joined.join("|") + " " + String(joined.length);
}

export function fixedReceiver(): string {
  return concatFixed`a\n${1}b${2}c`;
}

export function growingReceiver(): string {
  return concatGrowing`a\n${1}b${2}c`;
}

export function noSubstitutions(): string {
  return concatFixed`a\n`;
}

export function emptyCookedPieces(): string {
  return concatFixed`${1}b${2}`;
}

// Plain array controls. Keep the receiver's layout and cooked strings the same.
export function fixedReceiverControl(): string {
  const joined = ["x"].concat(["a\n", "b", "c"]);
  return joined.join("|") + " " + String(joined.length);
}

export function growingReceiverControl(): string {
  const prefix = ["x"];
  prefix.push("y");
  const joined = prefix.concat(["a\n", "b", "c"]);
  return joined.join("|") + " " + String(joined.length);
}

export function noSubstitutionsControl(): string {
  const joined = ["x"].concat(["a\n"]);
  return joined.join("|") + " " + String(joined.length);
}

export function emptyCookedPiecesControl(): string {
  const joined = ["x"].concat(["", "b", ""]);
  return joined.join("|") + " " + String(joined.length);
}
