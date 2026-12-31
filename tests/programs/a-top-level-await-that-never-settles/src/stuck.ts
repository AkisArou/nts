console.log("stuck");
await new Promise<void>(() => {});
console.log("not reached");

export {};
