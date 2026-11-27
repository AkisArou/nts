// Standalone targets have no Node async-hook observers. The
// scheduler still assigns each timer an identity and restores the active
// resource around a callback.
let nextId = 1;
let currentId = 1;
const parents: number[] = [];

/** @ntsAbi intrinsic */
declare function nts_console_write(line: string, toStderr: boolean): void;

export class AsyncContextFrame {
  static current(): AsyncContextFrame | undefined {
    return undefined;
  }

  static exchange(_frame: AsyncContextFrame | undefined): AsyncContextFrame | undefined {
    return undefined;
  }

  static setCurrent(_frame: AsyncContextFrame | undefined): void {}
}

export function newAsyncId(): number { return ++nextId; }
export function getDefaultTriggerAsyncId(): number { return currentId; }
export function initHooksExist(): boolean { return false; }
export function emitInit(_id: number, _kind: string, _trigger: number, _resource: object): void {}
export function emitBefore(id: number, _trigger: number, _resource: object): void {
  parents.push(currentId);
  currentId = id;
}
export function emitAfter(_id: number): void {
  const parent = parents.pop();
  if (parent !== undefined) currentId = parent;
}
export function emitDestroy(_id: number): void {}

export function emitWarning(message: string, name: string, _code: string): void {
  nts_console_write(name + ": " + message, true);
}
