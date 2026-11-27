import { ERR_OUT_OF_RANGE } from "../../internal/errors.ts";
import { validateFunction, validateNumber } from "../../internal/validators.ts";
import { emitWarning } from "./activity.ts";
import { TIMEOUT_MAX, Timeout, insert, type TimerCallback } from "./timeout.ts";

/**
 * Validate a duration given to an API that takes one directly, such as a
 * socket's idle timeout.
 *
 * Stricter than the `Timeout` constructor, which clamps: here a bad duration
 * is the caller's mistake rather than a value to rescue, so it throws. An
 * overflow is still clamped, because a very large idle timeout means "never"
 * and refusing it would be less useful than truncating it.
 */
export function getTimerDuration(msecs: unknown, name: string): number {
  validateNumber(msecs, name);
  const value = msecs;
  if (value < 0 || !Number.isFinite(value)) {
    throw new ERR_OUT_OF_RANGE(name, "a non-negative finite number", value);
  }

  if (value > TIMEOUT_MAX) {
    emitWarning(
      `${value} does not fit into a 32-bit signed integer.\nTimer duration was truncated to ${TIMEOUT_MAX}.`,
      "TimeoutOverflowWarning",
      "",
    );
    return TIMEOUT_MAX;
  }

  return value;
}

/** A timeout that does not hold the process open, for internal use. */
export function setUnrefTimeout<Args extends unknown[]>(
  callback: TimerCallback<Args>,
  after?: number,
  ...args: Args
): Timeout<Args> {
  // Checked even though the caller is internal: this is the entry point other
  // subsystems reach for, and a non-function stored now fails much later, in
  // the drain, where nothing points back at who scheduled it.
  validateFunction(callback, "callback");
  const timer = new Timeout(callback, after, args, false, false);
  insert(timer, timer._idleTimeout);
  return timer;
}

