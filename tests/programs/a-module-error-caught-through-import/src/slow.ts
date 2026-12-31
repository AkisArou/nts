console.log("slow");
await new Promise<void>((resolve) => { setTimeout(() => resolve(), 5); });
console.log("slow 2");

export const slow = "slow";
