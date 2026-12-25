type CloseResult = { code: number; next: number };

function* closeCycle(code: number = 14): Generator<CloseResult, void, unknown> {
  yield { code, next: code + 1 };
}

for (const result of closeCycle(21)) {
  console.log(result.code, result.next);
}
