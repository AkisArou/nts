// expect: a read of ambient `bufferOption` declared as `"maxByteLength"` whose runtime supplier has type `number`
// Control: replace the supplier with `const bufferOption = "maxByteLength";`.
const bufferOption: number = 4;

namespace Trial {
    declare const bufferOption: "maxByteLength";

    export function readOption(): boolean {
        return new ArrayBuffer(4, { [bufferOption]: 16 }).resizable;
    }
}

export function read(): boolean { return Trial.readOption(); }
