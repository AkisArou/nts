import {createHash} from 'node:crypto';
import toolchainPin from './oracle-toolchain.json' with {type:'json'};

const source=`import data from './data.json' with {type:'json'};
export const value=data.value;await Promise.resolve();void import('./other.js');
class Base { declare item:number; }
Object.defineProperty(Base.prototype,'item',{configurable:true,set(value:number){console.log(value);}});
class Derived extends Base { item=7; } export const field=new Derived();
`;
export const ORACLE_DEFAULT_PROGRAM={
  entry:'main.ts',
  files:{'main.ts':source,'data.json':'{"value":19}','other.ts':'export const value=23;'},
  roots:['main.ts','other.ts'],
  targets:[null,'ES5',...Array.from({length:12},(_,index)=>'ES'+(2015+index)),'ESNext'],
  options:{strict:true,noEmit:true,types:[]},
};
export const ORACLE_SAMPLE_OPTIONS={strict:true,target:'ES2026',types:[],rootDir:'.',rewriteRelativeImportExtensions:true};

export type OracleProgramSample={
  files:Record<string,string>;
  roots:string[];
  options:Record<string,unknown>;
  expectedDiagnostic?:number;
};

/** Bind the answers to the fixture inputs and every platform's pinned SDK bytes. */
export function oracleProgramInputsSha256():string{
  const platforms=Object.entries(toolchainPin.platforms).sort(([a],[b])=>a.localeCompare(b,'en'))
    .map(([name,{version,packageSha256,nativeSha256,nativePackageSha256}])=>
      [name,version,packageSha256,nativeSha256,nativePackageSha256]);
  return createHash('sha256').update(JSON.stringify({
    defaults:ORACLE_DEFAULT_PROGRAM,sampleOptions:ORACLE_SAMPLE_OPTIONS,samples:ORACLE_PROGRAM_SAMPLES,platforms,
  })).digest('hex');
}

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
const packageSample=(suffix:string):OracleProgramSample=>{
  const main='src/main.'+suffix,member='src/index.'+suffix;
  return {
    files:{
      'package.json':JSON.stringify({type:suffix==='cts'?'commonjs':'module'}),
      [main]:"import {value} from './index."+suffix+"';console.log(value);",
      [member]:'enum Choice { Value=19 } export const value=Choice.Value;',
    },roots:[main,member],options:{module:'NodeNext',moduleResolution:'NodeNext'},
  };
};
const tsx=(jsx:string):OracleProgramSample=>({
  files:{
    'package.json':'{"type":"module"}',
    'src/main.ts':"import {value} from './value.tsx'; console.log(value);",
    'src/value.tsx':'export const value:number=19;',
    'src/value.ts':'export const value:number=23;',
  },
  roots:['src/main.ts','src/value.tsx'],
  options:{jsx,module:'ESNext',moduleResolution:'Bundler'},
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
  'mixed-node-next':{
    files:{'package.json':'{"type":"module"}',
      'src/main.mts':"import {c} from './c.cts'; import {m} from './m.mts'; console.log(c+m);",
      'src/c.cts':'export const c:number=19;',
      'src/m.mts':'export const m:number=23;'},
    roots:['src/main.mts','src/c.cts','src/m.mts'],options:{module:'NodeNext',moduleResolution:'NodeNext'},
  },
  'node-package-ts':packageSample('ts'),
  'node-package-mts':packageSample('mts'),
  'node-package-cts':packageSample('cts'),
  'tsx-rewrite':tsx('react-jsx'),
  'tsx-preserve':tsx('preserve'),
  'namespace-enums':commonJS(
    "enum Choice { A=4 } namespace Units { export const base=10; } namespace Units { export function twice() { return base*2; } } declare const enum Flags { Both=3 } class Box { constructor(public value:number) {} } console.log(JSON.stringify([Choice.A,Units.twice(),Flags.Both,new Box(8).value]));",
    'ES2026'),
  'enum-negative-zero':commonJS("enum E { NegativeZero=-0 } console.log(JSON.stringify([Object.is(E.NegativeZero,-0),Object.is(-0,-0)]));",'ES2026'),
  'commonjs-filename':commonJS("declare const __filename:string; export const value:number=9; console.log(value, __filename.endsWith('/src/main.ts'));",'ES2026'),
  'original-stack':{
    files:{'src/main.ts':`class Box {
  constructor(public value:number) {}
}
function fail():never {
  const box=new Box(3);
  throw new Error('stack-'+box.value);
}
fail();
`},roots:['src/main.ts'],options:{module:'ESNext',moduleResolution:'Bundler',sourceMap:true},
  },

};
