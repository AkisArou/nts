// Guards frame placement from the shared memory proof (`hir::memory`): both
// `box` and `item` are frame objects, and `throughCall` passes `item` to a
// callee that stores it into `box` only through a further call. A store
// relation read off the callee's own body misses that store, so `item` gives
// up its `label` at the call while `box.child` still names it; the string
// allocated next reuses the block and the answer changes (909 for 609).
// `directStore` is the control: the same program with the store one call
// nearer, which every compiler answered correctly.
class Named {
    label: string;
    constructor(n: number) {
        this.label = "label" + n;
    }
}

class Holder {
    child: Named | null = null;
}

function store(box: Holder, item: Named): void {
    box.child = item;
}

function storeThroughCall(box: Holder, item: Named, n: number): void {
    if (n > 0) {
        store(box, item);
    } else if (n < 0) {
        store(box, item);
    }
}

export function throughCall(n: number): number {
    const box = new Holder();
    const item = new Named(n);
    storeThroughCall(box, item, n);
    const after = new Named(n + 1000);
    return box.child === null ? after.label.length : box.child.label.length * 100 + after.label.length;
}

export function directStore(n: number): number {
    const box = new Holder();
    const item = new Named(n);
    if (n > 0) {
        store(box, item);
    } else if (n < 0) {
        store(box, item);
    }
    const after = new Named(n + 1000);
    return box.child === null ? after.label.length : box.child.label.length * 100 + after.label.length;
}
