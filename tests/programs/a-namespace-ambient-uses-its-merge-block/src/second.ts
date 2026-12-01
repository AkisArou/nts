const slot = 37;
namespace ScriptMerge {
    declare const slot: number;
    export function secondSlot(): number { return slot; }
}
console.log(ScriptMerge.secondSlot());
