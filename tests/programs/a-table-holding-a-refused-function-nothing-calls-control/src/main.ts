// The control of `a-table-holding-a-refused-function-nothing-calls`: the same
// program with a `detach` that compiles.
type Named = (tag: string) => string;

function plain(tag: string): string {
  return "plain " + tag;
}
function detach(tag: string): string {
  return tag + String(tag === "");
}

const api: { plain: Named; detach?: Named } = { plain, detach };
const list: Named[] = [plain, detach];
const table = new Map<string, Named>([["plain", plain], ["detach", detach]]);

console.log(api.detach === undefined, typeof api.detach, api.plain("a"));
console.log(list.length, list.indexOf(detach), list[0]!("b"));
console.log(table.size, table.has("detach"), table.get("plain")!("c"));

export function held(more: number): number {
  return list.length + table.size + more;
}
export function throughTheTables(tag: string): string {
  return api.plain(tag) + list[0]!(tag) + table.get("plain")!(tag);
}
