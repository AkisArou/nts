// expect: NTS1001 capturing a widened mutable Map view in an object literal member without a shared proof of its value representation (see #1046, #1047, #1048)
//
// The shared contents proof belongs to #1046. The narrowed reads in #1047
// and #1048 must preserve writes through the original map's wider aliases.
export function widerView(value: number): unknown {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  const hook = {
    set item(next: number) {
      if (next > 0) wide.set("item", undefined);
    },
  };
  hook.item = value;
  return narrow.get("item");
}

export function sameView(value: number): unknown {
  const map = new Map<string, number>();
  const hook = {
    set item(next: number) {
      if (next > 0) map.set("item", next);
    },
  };
  hook.item = value;
  return map.get("item");
}
