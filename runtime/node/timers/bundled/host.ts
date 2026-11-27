// Standalone host operations for the shared timer scheduler.
/** @ntsAbi intrinsic */
declare function nts_node_timer_arm(
  drain: (now: number) => void, delay: number, referenced: boolean,
): void;

/** @ntsAbi intrinsic */
declare function nts_node_timer_disarm(): void;

/** @ntsAbi intrinsic */
declare function nts_node_timer_refer(referenced: boolean): void;

/** @ntsAbi intrinsic */
declare function nts_node_timer_now(): number;

/** @ntsAbi intrinsic */
declare function nts_checkpoint(): void;

let drain: ((now: number) => void) | undefined;
let referenced = false;

export function installTimerDrain(callback: (now: number) => void): void {
  drain = callback;
}

export function schedule(delay: number): void {
  const callback = drain;
  if (callback === undefined) throw new Error("timer drain is missing");
  nts_node_timer_arm(callback, delay, referenced);
}

export function toggleRef(value: boolean): void {
  referenced = value;
  nts_node_timer_refer(value);
}

export const cancel = nts_node_timer_disarm;
export const now = nts_node_timer_now;
export const checkpoint = nts_checkpoint;
