import "./constant.ts";
function refusedInitializer(): boolean { return eval("true"); }
export const sha256 = refusedInitializer();
