namespace Inside {
    declare const C: Supplier;
    export function probe(): boolean { return {} instanceof C; }
}

function direct(): boolean { return {} instanceof C; }

let armCaught = false, controlCaught = false;
try { Inside.probe(); } catch { armCaught = true; }
try { direct(); } catch { controlCaught = true; }

class C {}
type Supplier = typeof C;

export function arm(): boolean { return armCaught; }
export function control(): boolean { return controlCaught; }
export function initializedArm(): boolean { return Inside.probe(); }
export function initializedControl(): boolean { return direct(); }
