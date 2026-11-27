import * as host from "./host.ts";
import { Timeout, clearTimeout, insert, processTimers } from "../src/timeout.ts";

host.installTimerDrain(processTimers);
const noArguments: [] = [];

export function scheduleNodeTimer(callback: () => void, delay: number, repeat: boolean): Timeout {
  const timeout = new Timeout(callback, delay, noArguments, repeat, true);
  insert(timeout, timeout._idleTimeout);
  return timeout;
}

export function cancelNodeTimer(timeout: Timeout | undefined): void {
  clearTimeout(timeout);
}
