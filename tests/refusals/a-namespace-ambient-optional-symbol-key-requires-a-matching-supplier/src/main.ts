// expect: a read of ambient `key` declared as `typeof symbol` whose runtime supplier has type `number`

const symbol = Symbol("slot");
type Slot = typeof symbol;
const key: number = 4;
class Receiver { [symbol] = 7; }
class Callable { [symbol] = (): number => 11; }

namespace Subject {
    declare const key: Slot;
    export function optional(receiver: Receiver | undefined): number {
        return receiver?.[key] ?? -1;
    }
    export function plain(receiver: Receiver): number {
        return receiver[key] ?? -1;
    }
    export function call(receiver: Callable | undefined): number {
        return receiver?.[key]?.() ?? -1;
    }
}

export function optionalPresent(): number { return Subject.optional(new Receiver()); }
export function optionalAbsent(): number { return Subject.optional(undefined); }
export function plainPresent(): number { return Subject.plain(new Receiver()); }
export function optionalCall(): number { return Subject.call(new Callable()); }
