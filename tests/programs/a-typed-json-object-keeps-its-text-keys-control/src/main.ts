// The same texts as the observer fixture, with only declared slot reads.

interface Row { alpha: number; beta: string; }

function document(n: number): string {
  if (n === 0) return '{"alpha":1,"beta":"a"}';
  if (n === 1) return '{"alpha":1,"extra":{"enabled":true},"beta":"a"}';
  if (n === 2) return '{"beta":"b","alpha":2}';
  if (n === 3) return '{"beta":"first","alpha":3,"beta":"last","extra":false,"extra":null}';
  if (n === 4) return '{"9":9,"beta":"c","01":true,"2":2,"alpha":4,"4294967295":false,"0":0}';
  return '{"alpha":5,"__proto__":8,"\u0062eta":"d"}';
}

export function observe(n: number): string {
  const row: Row = JSON.parse(document(n));
  row.alpha += 10;
  return row.alpha + ":" + row.beta;
}
