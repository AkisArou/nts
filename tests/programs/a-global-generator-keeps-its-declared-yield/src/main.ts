type CloseResult = { code: number; next: number };

function* close(code: number = 14): Generator<CloseResult, void, unknown> {
  yield { code, next: code + 1 };
}

for (const result of close(21)) {
  console.log(result.code, result.next);
}
