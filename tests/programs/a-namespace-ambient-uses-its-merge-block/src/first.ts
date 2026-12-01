// The checker merges ScriptMerge across both scripts. Its private slot is
// bound only inside this namespace declaration's JavaScript closure.
namespace ScriptMerge {
    function slot(): number { return 41; }
    export function firstSlot(): number { return slot(); }
}
console.log(ScriptMerge.firstSlot());
