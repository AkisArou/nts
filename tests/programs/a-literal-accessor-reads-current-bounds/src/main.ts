export function unrelatedIndexAfterGetter(change: number): number | undefined {
  const items = [11, 22, 33];
  const other = [11, 22, 33];
  const alias = other;
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2];
  return undefined;
}

export function closedUnionAfterGetter(change: number): number | string {
  const items = [11, 22, 33];
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  hook.effect;
  return items[1];
}

export function assertedPresent(index: number): number {
  const items = [11, 22, 33];
  const hook = {
    get effect(): number {
      if (index > 0) items.pop();
      return items.length;
    },
  };
  hook.effect;
  return items[index & 1]!;
}

export function dataViewAfterSetter(change: number): number {
  const buffer = new ArrayBuffer(4);
  const view = new DataView(buffer);
  view.setUint8(0, 71);
  const hook = {
    set effect(next: number) {
      if (next > 0) buffer.transfer();
    },
  };
  try {
    hook.effect = change;
    return view.getUint8(change < 0 ? 4 : 0);
  } catch (error) {
    if (error instanceof TypeError) return -1;
    if (error instanceof RangeError) return -2;
    throw error;
  }
}

function viewLength(view: DataView): number {
  return view.byteLength;
}

function viewOffset(view: DataView): number {
  return view.byteOffset;
}

export function dataViewExtentAfterSetter(change: number): number {
  const buffer = new ArrayBuffer(4);
  const view = new DataView(buffer, 1, 2);
  const hook = {
    set effect(next: number) {
      if (next > 0) buffer.transfer();
    },
  };
  hook.effect = change;
  let length: number;
  try {
    length = viewLength(view);
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
    length = -1;
  }
  try {
    return length * 10 + viewOffset(view);
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
    return length * 10 - 1;
  }
}

export function distinctField(change: number): number {
  const items = [11, 22, 33];
  const holder = { items: [11, 22, 33] };
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (hook.effect > 0) return holder.items[2] ?? -5;
  return -5;
}

export function fieldReadBeforeMutation(change: number): number {
  const items = [11, 22, 33];
  const holder = { items };
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  const result = holder.items[2];
  if (hook.effect > 0) return result ?? -5;
  return -5;
}

function trim(items: number[]): void { items.pop(); }
export function unrelatedHelperArgument(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const other = [11, 22, 33];
  const hook = {
    get effect(): number {
      if (change > 0) { trim(other); }
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2] ?? -5;
  return -5;
}
