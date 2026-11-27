class TimerSlot {
  timer: NodeJS.Timeout;

  constructor(timer: NodeJS.Timeout) {
    this.timer = timer;
  }
}

class Timeout {
  code = 7;
}

if (new Timeout().code !== 7) throw new Error("local Timeout layout was lost");

const armed: ReturnType<typeof setTimeout>[] = [];
const timeout = setTimeout(() => { throw new Error("cancelled timeout fired"); }, 5);
armed.push(timeout);
const interval = setInterval(() => { throw new Error("cancelled interval fired"); }, 5);
const slot = new TimerSlot(interval);

if (armed[0] !== timeout || armed[0] === slot.timer) throw new Error("timer identity was lost");
if (armed[0].unref() !== timeout || armed[0].hasRef()) throw new Error("array unref failed");
if (armed[0].ref() !== timeout || !armed[0].hasRef()) throw new Error("array ref failed");
if (armed[0].refresh() !== timeout) throw new Error("array refresh changed timer identity");
if (slot.timer.unref() !== interval || slot.timer.hasRef()) throw new Error("field unref failed");
if (slot.timer.ref() !== interval || !slot.timer.hasRef()) throw new Error("field ref failed");
if (slot.timer.refresh() !== interval) throw new Error("field refresh changed timer identity");

// This runs after storing the handles and before either delayed callback.
Promise.resolve().then(() => {
  clearTimeout(armed[0]);
  clearTimeout(slot.timer);
  clearInterval(slot.timer);
  const closing = setTimeout(() => { throw new Error("closed timeout fired"); }, 5);
  if (closing.close() !== closing) throw new Error("close changed timer identity");
  // Both duration lists are live before the microtask returns.
  setTimeout(() => { console.log("short timer fired"); }, 1);
  setTimeout(() => { console.log("timers cleared"); }, 15);
});
