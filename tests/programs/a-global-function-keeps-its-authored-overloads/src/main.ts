function stop(code: number): number;
function stop(code: number, offset: number): number;
function stop(code: number = 14, offset: number = 1): number | string {
  return code + offset;
}

console.log(stop(21), stop(21, 3));
