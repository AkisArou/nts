function tag(_parts: TemplateStringsArray): string {
    return "tag";
}

const receiver = { tag };
const key = "tag";

namespace ThroughKey {
    declare const key: "tag";
    export function read(): string {
        return receiver[key]`text`;
    }
}

export function computed(): string {
    return receiver[key]`text`;
}

export function ambientKey(): string {
    return ThroughKey.read();
}

export function control(): string {
    return receiver.tag`text`;
}

let seen = 0;
function orderedTag(_parts: TemplateStringsArray, value: number): number {
    return seen * 10 + value;
}
const ordered = { tag: orderedTag };

function readReceiver(): typeof ordered {
    seen = seen * 10 + 1;
    return ordered;
}

function readKey(): "tag" {
    seen = seen * 10 + 2;
    return "tag";
}

function substitute(): number {
    seen = seen * 10 + 3;
    return 4;
}

export function evaluationOrder(): number {
    seen = 0;
    return readReceiver()[readKey()]`text${substitute()}`;
}

export function evaluationOrderControl(): number {
    seen = 0;
    const record = readReceiver();
    readKey();
    return record.tag`text${substitute()}`;
}

function throwingTag(_parts: TemplateStringsArray): string {
    throw new Error("tag");
}
const throwing = { tag: throwingTag };

export function catchComputedTag(): string {
    try {
        return throwing[key]`text`;
    } catch {
        return "caught";
    }
}

export function catchControl(): string {
    try {
        return throwingTag`text`;
    } catch {
        return "caught";
    }
}
