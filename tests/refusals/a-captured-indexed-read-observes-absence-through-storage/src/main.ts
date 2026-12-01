// expect: NTS1001 an indexed read after a captured literal member changes its index or storage (see #1296)

function third(items: number[]): number | undefined {
  return items[2];
}

export function throughArgument(change: number): number | undefined {
  const items = [11, 22, 33];
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (hook.effect > 0) return third(items);
  return undefined;
}

export function throughField(change: number): number | undefined {
  const items = [11, 22, 33];
  const holder = { items };
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (hook.effect > 0) return holder.items[2];
  return undefined;
}

export function throughSharedBuffer(change: number): number | undefined {
  const buffer = new ArrayBuffer(8, { maxByteLength: 8 });
  const first = new DataView(buffer, 1, 3);
  const second = new Uint8Array(buffer, 2, 4);
  second[2] = 33;
  const hook = {
    get effect(): number {
      if (change > 0) first.buffer.resize(3);
      return change;
    },
  };
  hook.effect;
  return second[2];
}

export function nullishThroughAlias(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2] ?? -5;
  return -5;
}

export function nullishWithTypeAssertion(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (hook.effect > 0) return (alias[2] as number | undefined) ?? -5;
  return -5;
}

export function comparesUndefined(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2] === undefined ? -5 : 10;
  return -5;
}

function trim(items: number[]): void { items.pop(); }
export function throughMutationHelper(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const hook = {
    get effect(): number {
      if (change > 0) trim(items);
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2] ?? -5;
  return -5;
}

export function afterCallingHelper(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const hook = {
    get effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  const invoke = (): number => hook.effect;
  if (invoke() > 0) return alias[2] ?? -5;
  return -5;
}

interface EffectHook { effect(): number; }
function invokeEffect(hook: EffectHook): number { return hook.effect(); }

export function afterCallingStoredMethod(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const hook: EffectHook = {
    effect(): number {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (invokeEffect(hook) > 0) return alias[2] ?? -5;
  return -5;
}

export function afterCallingStoredFunction(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const hook: EffectHook = {
    effect: (): number => {
      if (change > 0) items.pop();
      return items.length;
    },
  };
  if (invokeEffect(hook) > 0) return alias[2] ?? -5;
  return -5;
}

export function throughCapturedFunction(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const trim = change > 0 ? (): void => { items.pop(); } : (): void => {};
  const hook = {
    get effect(): number {
      if (change > 0) { trim(); }
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2] ?? -5;
  return -5;
}

interface Trimmer { trim(): void; }
export function throughInterfaceCall(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const receiver: Trimmer = { trim(): void { items.pop(); }, };
  const hook = {
    get effect(): number {
      if (change > 0) { receiver.trim(); }
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2] ?? -5;
  return -5;
}

export function throughStoredCallback(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const callbacks = { trim: (): void => { items.pop(); } };
  const hook = {
    get effect(): number {
      if (change > 0) { callbacks.trim(); }
      return items.length;
    },
  };
  if (hook.effect > 0) return alias[2] ?? -5;
  return -5;
}

function expose(holder: { items: number[] }, items: number[]): void { holder.items = items; }
export function throughExposedField(change: number): number {
  const items = [11, 22, 33];
  const alias = items;
  const holder = { items: [11, 22, 33] };
  const hook = {
    get effect(): number {
      if (change > 0) { expose(holder, items); items.pop(); }
      return items.length;
    },
  };
  if (hook.effect > 0) return holder.items[2] ?? -5;
  return -5;
}
