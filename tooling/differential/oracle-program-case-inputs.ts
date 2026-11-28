type OracleProgramSample={
  files:Record<string,string>;
  roots:string[];
  options:Record<string,unknown>;
  expectedDiagnostic?:number;
};

const imports=(extension:string,value:number,type:'module'|'commonjs'):OracleProgramSample=>{
  const entry='src/main.'+extension,provider='src/value.'+extension;
  return {
    files:{
      'package.json':JSON.stringify({type}),
      [entry]:"import {value} from './value."+extension+"'; console.log(value);\n",
      [provider]:'export const value:number='+value+';\n',
    },
    roots:[entry,provider],
    options:{module:'NodeNext',moduleResolution:'NodeNext'},
  };
};
const preserve=(typeOnly:boolean):OracleProgramSample=>({
  files:{
    'package.json':'{"type":"commonjs"}',
    'src/main.ts':(typeOnly?"import type {Value} from './types.ts';\n":'')+'console.log(this===undefined);\n',
    'src/types.ts':'export interface Value {value:number;}\n',
  },
  roots:['src/main.ts','src/types.ts'],
  options:{module:'Preserve',moduleResolution:'Bundler'},
});
const decorators=`function doubled(target:()=>number){return function(){return target()*2;};}
export class Thing { DECORATOR value(){return 5;} }
console.log(new Thing().value());
`;
const fields=`class Base { declare item:number; }
Object.defineProperty(Base.prototype,'item',{configurable:true,get(){return 0;},set(value:number){console.log('setter',value);}});
class Derived extends Base { item=7; }
new Derived();export {};
`;
const syntax=`function doubled(target:()=>number){return function(){return target()*2;};}
class Thing { @doubled value(){return 5;} }
using resource=null;
console.log(JSON.stringify([new Thing().value(),resource===null,/[a&&a]/v.test('a'),/(?i:a)/.test('A')]));export {};
`;
const commonJS=(body:string,target:string,expectedDiagnostic?:number):OracleProgramSample=>({
  files:{'package.json':'{"type":"commonjs"}','src/main.ts':body},
  roots:['src/main.ts'],options:{module:'NodeNext',moduleResolution:'NodeNext',target},expectedDiagnostic,
});
export const ORACLE_PROGRAM_SAMPLES={
  'strict-rewrite':imports('ts',17,'module'),
  'mts-import':imports('mts',19,'module'),
  'cts-import':imports('cts',19,'module'),
  'nodenext-commonjs':imports('ts',19,'commonjs'),
  'nodenext-module':imports('ts',19,'module'),
  'preserve-types':preserve(true),
  'preserve-script':preserve(false),
  'decorated':commonJS(decorators.replace('DECORATOR','@doubled'),'ESNext'),
  'undecorated':commonJS(decorators.replace('DECORATOR',''),'ESNext'),
  'set-fields':commonJS(fields,'ES2021'),
  'define-fields':commonJS(fields,'ES2022'),
  'runtime-syntax':commonJS(syntax,'ESNext'),
  'old-runtime-syntax':commonJS(syntax,'ES2024',18062),
};
