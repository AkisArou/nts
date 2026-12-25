function stopCycle(code: number): number;
function stopCycle(code: number, offset: number): number;
function stopCycle(code: number = 14, offset: number = 1): number | string {
  return code + offset;
}

console.log(stopCycle(21), stopCycle(21, 3));
