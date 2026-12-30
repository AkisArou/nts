// expect: a write to builtin `parseFloat`
export function aliasedWrite() {
  const fn = Number.parseFloat;
  (fn as unknown as { name: string }).name = "changed";
}

export function ordinaryWrite(): string {
  const object = { name: "original" };
  object.name = "changed";
  return object.name;
}
