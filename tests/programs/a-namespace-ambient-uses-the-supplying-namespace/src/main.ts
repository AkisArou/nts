import { Ns as A } from "./a.js";
import { Ns as C } from "./c.js";
namespace Subject {
    declare const C: typeof A;
    export function plain(): number { return C.get(); }
    export function wrapped(): number { return ((C)["get"])(); }
    export function nested(): number { return C.Part.detail(); }
}

export function read(): number { return Subject.plain(); }
export function readWrapped(): number { return Subject.wrapped(); }
export function readNested(): number { return Subject.nested(); }
export function control(): number { return C.get(); }
export function nestedControl(): number { return C.Part.detail(); }
