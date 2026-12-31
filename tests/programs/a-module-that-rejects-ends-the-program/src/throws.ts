console.log("throws");
await 0;
Promise.resolve().then(() => console.log("a job"));
setTimeout(() => console.log("not reached"), 0);
throw new RangeError("the module fails");

export {};
