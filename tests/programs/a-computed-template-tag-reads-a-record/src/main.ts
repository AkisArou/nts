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
