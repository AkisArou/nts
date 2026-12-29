// expect: NTS1001 a top-level `await` is not supported by this lowering yet
// Control: remove `await`. The named base needs no evaluation.
class Base {}

export class Child extends (await Base) {}
console.log(42);

// Control: use `Base` directly for this heritage operand.
const holder = {
    get base(): typeof Base { console.log(41); return Base; },
};
export class ThroughGetter extends holder.base {}
