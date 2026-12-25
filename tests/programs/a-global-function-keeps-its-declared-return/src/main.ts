type CloseResult = { code: number; next: number };

function close(code: number = 14): CloseResult {
  return { code, next: code + 1 };
}

const result = close(21);
console.log(result.code, result.next);
