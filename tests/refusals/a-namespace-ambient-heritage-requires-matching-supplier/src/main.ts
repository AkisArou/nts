// expect: a read of ambient `Base` declared as `typeof Base` whose runtime supplier has type `number`

const Base: number = 4;
namespace Inside {
    declare class Base {}
    export class Child extends Base {}
    export function test(): number { return new Child() instanceof Child ? 7 : 9; }
}

export function arm(): number { return Inside.test(); }
console.log(arm());
