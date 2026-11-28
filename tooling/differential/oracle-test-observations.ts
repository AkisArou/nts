/** Supply only observed operations. Unexpected access fails at its owner. */
export function observed<T extends object>(owner:string,answers:Partial<T>):T{
  return new Proxy(answers,{
    get(target,key,receiver){
      if(!Object.hasOwn(target,key))throw Error(`missing ${owner} observation: ${String(key)}`);
      return Reflect.get(target,key,receiver);
    },
  }) as T;
}

export function requiredObservation<Key,Value>(owner:string,answers:ReadonlyMap<Key,Value>,key:Key):Value{
  if(!answers.has(key))throw Error(`missing ${owner} observation: ${String(key)}`);
  return answers.get(key)!;
}
