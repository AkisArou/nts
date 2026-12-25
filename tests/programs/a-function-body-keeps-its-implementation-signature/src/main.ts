type Completion = { code: number; next: number };

function complete(code: number): Completion;
function complete(code: number, offset: number): Completion;
function complete(code: number, offset = 1): Completion {
  return { code, next: code + offset };
}

const first = complete(14);
const second = complete(20, 3);
console.log(first.code, first.next, second.code, second.next);
