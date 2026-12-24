// expect-ir: c llvm: count call.extern(nts_map_get_substring) in coordinates == 1
// expect-ir: c llvm: count call.extern(nts_map_has_substring) in coordinates == 1
// expect-ir: c llvm: count call.extern(nts_str_substring_range) in coordinates == 1
// expect-ir: c llvm: count call.extern(nts_str_substring_hash) in coordinates == 0
// expect-ir: c llvm: count call.extern(nts_str_substring) in coordinates == 0
// expect-ir: c llvm: count call.extern(nts_map_get_substring) in lastSourceUse == 1
// expect-ir: c llvm: count call.extern(nts_str_substring) in setControl == 1
// expect-ir: c llvm: count call.extern(nts_map_entry_substring) in pairedUpdate >= 1
// expect-ir: c llvm: count call.extern(nts_map_entry_set_substring_f64) in pairedUpdate >= 1
// expect-ir: c llvm: count call.extern(nts_str_substring_range) in pairedUpdate#whole == 1
// expect-ir: c llvm: count call.extern(nts_str_substring_hash) in pairedUpdate#whole == 1
// expect-ir: c llvm: count call.extern(nts_str_substring) in pairedUpdate == 0
// expect-ir: c llvm: count call.extern(nts_map_entry_set_substring) in pairedTagged >= 1
// expect-ir: c llvm: count call.extern(nts_str_substring) in pairedTagged == 0
// expect-ir: jvm: count call.extern(nts_str_substring) in coordinates == 1

export function coordinates(from: number, to: number): string {
  const map = new Map<string | number, string | undefined>();
  map.set(1, "number");
  map.set("aé", "Latin-1");
  map.set("😀", "pair");
  map.set("\uD83D", "high");
  map.set("\uDE00", "low");
  map.set("", undefined);
  const key = "aé😀z".substring(from, to);
  return map.has(key) ? (map.get(key) ?? "present undefined") : "missing";
}

export function lastSourceUse(seed: number): string {
  const map = new Map<string, string>();
  map.set("some text", "hit");
  const source = "prefix some text " + String(seed);
  return map.get(source.substring(7, 16)) ?? "missing";
}

export function setControl(seed: number): string {
  const map = new Map<string, string>();
  {
    const source = "prefix some text " + String(seed);
    map.set(source.substring(7, 16), "stored");
  }
  return map.get("some text") ?? "missing";
}

export function pairedUpdate(seed: number): number {
  const map = new Map<string, number>();
  const source = "abcabcabcz" + String(seed);
  for (let i = 0; i < 8; i++) {
    const key = source.substring(i, i + 3);
    map.set(key, (map.get(key) ?? 0) + 1);
  }
  return (map.get("abc") ?? 0) * 10 + map.size;
}

export function pairedTagged(seed: number): string {
  const map = new Map<string, string>();
  const source = "abcabcabc" + String(seed);
  for (let i = 0; i < 7; i += 3) {
    const key = source.substring(i, i + 3);
    map.set(key, (map.get(key) ?? "") + "!");
  }
  return map.get("abc") ?? "missing";
}
