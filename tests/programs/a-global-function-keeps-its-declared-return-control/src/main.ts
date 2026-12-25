type CloseResult = { code: number; next: number };

function closeCycle(code: number = 14): CloseResult {
  return { code, next: code + 1 };
}

const result = closeCycle(21);
console.log(result.code, result.next);
