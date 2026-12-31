// **A value of a type nts lays out nowhere is still a counted pointer.**
//
// `Listed`'s base is a library interface with members nts does not represent,
// so nothing lays `Listed` out, and nothing here reads a member through it.
// Storing into a slot of that type under reference counting takes the old
// value out to release it, and naming that value refused the whole function:
// `NTS2006 an object type with no layout`. Without counting nothing asked.
//
//   yielded      the slot is a generator's
//   overwritten  the slot is a field, given another object each time
//   emptied      the same, given `null` and an object in turn
//   movedOver    the value read is stored again, so it is retained too
//   kept         a map's value, released by the runtime: right before and after
//   control      `overwritten` where the type has a layout: right before and after
interface Listed extends Intl.ListFormatOptions {
  locale: string;
}

interface Row {
  at: number;
  held: Listed | null;
}

function* listed(n: number): Generator<Listed, void, unknown> {
  for (let i = 0; i < (n & 3); i++) yield { locale: `l${i}`, type: "unit" };
}

export function yielded(n: number): number {
  let count = 0;
  for (const _ of listed(n)) count += 1;
  return count;
}

export function overwritten(n: number): number {
  const rows: Row[] = [];
  for (let i = 0; i <= (n & 3); i++) rows.push({ at: i, held: null });
  let length = 0;
  for (let i = 0; i < 6; i++) {
    const own = { locale: `l${n}${i}`, type: "unit" as const };
    rows[i % rows.length].held = own;
    length += own.locale.length;
  }
  return length + rows.length;
}

export function emptied(n: number): number {
  const rows: Row[] = [{ at: n, held: null }];
  let empty = 0;
  for (let i = 0; i < 5; i++) {
    const own = { locale: `l${n}${i}`, type: "unit" as const };
    rows[0].held = (i & 1) === 0 ? own : null;
    if (rows[0].held === null) empty += 1;
  }
  return empty;
}

export function movedOver(n: number): boolean {
  const own = { locale: `l${n}`, type: "unit" as const };
  const rows: Row[] = [{ at: 0, held: own }, { at: 1, held: null }];
  for (let i = 0; i < 3; i++) {
    rows[1].held = rows[0].held;
    rows[0].held = null;
    rows[0].held = rows[1].held;
  }
  return rows[0].held === rows[1].held && rows[0].held !== null;
}

export function kept(n: number): number {
  const all = new Map<number, Listed>();
  for (let i = 0; i <= (n & 3); i++) {
    const own = { locale: `l${i}`, type: "unit" as const };
    all.set(i & 1, own);
  }
  return all.size;
}

interface Plain {
  locale: string;
  type: string;
}

interface PlainRow {
  at: number;
  held: Plain | null;
}

export function control(n: number): number {
  const rows: PlainRow[] = [];
  for (let i = 0; i <= (n & 3); i++) rows.push({ at: i, held: null });
  let length = 0;
  for (let i = 0; i < 6; i++) {
    const own = { locale: `l${n}${i}`, type: "unit" };
    rows[i % rows.length].held = own;
    length += own.locale.length;
  }
  return length + rows.length;
}
