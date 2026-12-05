namespace Holder {
    export class Actual {
        static get(value: number): number { return value + 11; }
    }
}
const key = "get";
const qualified = Holder.Actual;
export function optionalQualified(value: number): number {
    return Holder.Actual?.[key](value) ?? -1;
}
export function optionalAlias(value: number): number {
    return qualified?.[key](value) ?? -1;
}
export function lexicalControl(value: number): number {
    return Holder.Actual.get(value);
}
