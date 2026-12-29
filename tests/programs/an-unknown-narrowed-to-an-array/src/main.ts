// An `unknown` that `Array.isArray` narrows and a cast reads as `unknown[]`,
// as `fork` in `node:child_process` asks a caller's `stdio` for "ipc". The
// array it finds may hold any kind of element, so the search has to read the
// storage it was given. `named` is the control: the same search over a
// `string[]`.

export function named(stdio: string[]): boolean {
  return stdio.includes("ipc");
}

function asks(stdio: unknown): boolean {
  if (Array.isArray(stdio) && (stdio as readonly unknown[]).includes("ipc")) return true;
  return false;
}

export function mixed(seed: number): string {
  const stdio: unknown[] = ["pipe", seed, `i${(seed & 1) === 1 ? "pc" : "gnore"}`];
  return `${asks(stdio)} ${asks("ipc")} ${asks(seed)}`;
}
