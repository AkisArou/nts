// expect: a class heritage expression without a fixed runtime base
// Control: remove `await`. The named base needs no evaluation, and has a fixed identity.
class Base {}

export class Child extends (await Base) {}
console.log(42);

// Control: use `Base` directly for this heritage operand.
const holder = {
    get base(): typeof Base { console.log(41); return Base; },
};
export class ThroughGetter extends holder.base {}
