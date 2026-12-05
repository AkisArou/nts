const symbol = Symbol("slot");
type Slot = typeof symbol;
const key: Slot = symbol;
class Receiver { [symbol] = 7; }
class Callable { [symbol] = (): number => 11; }

namespace Subject {
    declare const key: Slot;
    export function read(present: boolean): number {
        const receiver = present ? new Receiver() : undefined;
        return receiver?.[key] ?? -1;
    }
    export function call(present: boolean): number {
        const receiver = present ? new Callable() : undefined;
        return receiver?.[key]?.() ?? -1;
    }
}

export function optionalRead(present: boolean): number { return Subject.read(present); }
export function optionalCall(present: boolean): number { return Subject.call(present); }
export function lexicalRead(present: boolean): number {
    const receiver = present ? new Receiver() : undefined;
    return receiver?.[symbol] ?? -1;
}
export function lexicalCall(present: boolean): number {
    const receiver = present ? new Callable() : undefined;
    return receiver?.[symbol]?.() ?? -1;
}
