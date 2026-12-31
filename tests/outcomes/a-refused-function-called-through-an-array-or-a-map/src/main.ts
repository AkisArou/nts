// **An array and a Map hold a refused function as an object does.**
//
// `Object.setPrototypeOf` is a permanent boundary, so `detach` is refused. The
// statement that put it in the Map used to be cut, so the Map answered a size of
// 1 where node answers 2, and the array kept a null that a call followed. Now
// both hold it, and the call stops by name.
//
// The control is `plain`, held in the same array and the same Map.
type Named = (tag: string) => string;

function plain(tag: string): string {
  return "plain " + tag;
}
function detach(tag: string): string {
  return tag + String(Object.setPrototypeOf({}, null) === null);
}

const list: Named[] = [plain, detach];
const table = new Map<string, Named>();
table.set("plain", plain);
table.set("detach", detach);
const handlers: Named[] = [];
function on(handler: Named): void {
  handlers.push(handler);
}
on(plain);
on(detach);

observe("list", String(list.length) + " " + list[0]!("a") + " " + String(list.indexOf(detach)));
observe("handlers", String(handlers.length) + " " + handlers[0]!("b"));
observe("table", String(table.size) + " " + table.get("plain")!("c"));
observe("refused", table.get("detach")!("x"));
done();
