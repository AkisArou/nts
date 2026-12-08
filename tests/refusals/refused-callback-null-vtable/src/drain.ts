// The unavailable eval call keeps the callback's module binding refused.
const pattern: string = eval("'x'");

export function onTimers(now: number): void {
  if (String(now).includes(pattern)) return;
}
