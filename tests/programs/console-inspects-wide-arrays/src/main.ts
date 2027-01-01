export function wide(): number {
  console.log([
    "漢字", "漢字", "漢字", "漢字", "漢字",
    "漢字", "漢字", "漢字", "漢字", "漢字",
    "漢字", "漢字", "漢字", "漢字", "漢字",
  ]);
  return 0;
}

export function wideControl(): number {
  const line = "  '漢字', '漢字', '漢字'";
  console.log("[\n" + (line + ",\n").repeat(4) + line + "\n]");
  return 0;
}
