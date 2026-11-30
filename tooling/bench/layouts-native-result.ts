export function nativeResult(raw:string,n:number,warmup:number,checksum:string) {
  if(!Number.isSafeInteger(n)||n<1||n>50_000_000)throw Error('invalid bounded repetition count');
  if(raw.trim().split('\n').length!==1)throw Error('one JSON output line required');
  const value=JSON.parse(raw);
  if(value.checksum!==checksum||!/^[0-9a-f]{16}$/.test(value.checksum)||value.n!==n||value.warmup!==warmup
    ||!Number.isFinite(value.nsPerOp)||value.nsPerOp<=0||!Number.isFinite(value.elapsedNs)||value.elapsedNs<=0)
    throw Error('invalid output/work protocol');
  const result=Buffer.from(checksum,'hex').readDoubleBE(0);
  let expected=result;for(let i=0;i<n;i++)expected+=result;
  if(!Number.isFinite(result)||!Number.isFinite(expected)||!Number.isFinite(value.sink)||!Object.is(value.sink,expected)||Math.abs(value.nsPerOp*n-value.elapsedNs)>1+n*1e-6)
    throw Error('aggregate/time consistency failed');
  return value;
}
