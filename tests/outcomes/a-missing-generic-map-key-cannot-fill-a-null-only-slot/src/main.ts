// A missing lookup produces undefined. A null-only slot cannot store it,
// so the false non-null assertion stops with this diagnostic:
// nts: refused: The native slot cannot hold this absent value
// The missingLookups fixture controls use slots that can hold undefined.
function read<T>(map: Map<string, T>, key: string): T {
  return map.get(key)!;
}

const map = new Map<string, string | null>();
map.set("present", "value");
observe("missing", String(read(map, "missing")));
done();
