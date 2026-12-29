/// <reference lib="es2015.core" />
/// <reference lib="es2017.string" />

// Entries used by the builtin binding. Instance operations take the time
// value from the compiler-owned Date layout.
export {
  dateUTC as Date$UTC,
  yearFromTime as Date$prototype$getUTCFullYear,
  monthFromTime as Date$prototype$getUTCMonth,
  dateFromTime as Date$prototype$getUTCDate,
  weekDay as Date$prototype$getUTCDay,
  hourFromTime as Date$prototype$getUTCHours,
  minuteFromTime as Date$prototype$getUTCMinutes,
  secondFromTime as Date$prototype$getUTCSeconds,
  millisecondFromTime as Date$prototype$getUTCMilliseconds,
} from "./calendar.ts";
export {
  formatISO as Date$prototype$toISOString,
  formatUTC as Date$prototype$toUTCString,
} from "./format.ts";
