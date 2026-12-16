import assert from 'node:assert/strict';
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';
import {gitArguments} from './git-arguments/main.ts';
import {parseRustRuntimeManifest,readRustRuntimeManifest} from './rust-runtime-declarations.ts';
import {checkRustRuntimeStructure} from './rust-runtime-structure.ts';
import {inspectRustRepoInputs,repoInputPaths,repoInputProblems} from './rust-repo-inputs.ts';
import {rustRuntimeDebtProblems} from './rust-runtime-path-debt.ts';
import {fileInput} from './reader-inputs/main.ts';
import type {ModuleDeclarations} from './reader-inputs/main.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest} from './test-wait.ts';

const declarations='tooling/gate/rust-runtime-inputs.json';
const memoryCensus=fileInput(new URL('../cli/tests/memory_census.rs',import.meta.url));
const cairoGir=fileInput(new URL('../cli/src/bind_gir/cairo-1.0.gir',import.meta.url));
const unicodeLibrary=fileInput(new URL('../../compiler/unicode/src/lib.rs',import.meta.url));
const unicodeBuildGuards=fileInput(new URL('../../compiler/unicode/src/build_guards.rs',import.meta.url));
const unicodeBuildNormalization=fileInput(new URL('../../compiler/unicode/build/normalization.rs',import.meta.url));
const unicodeUcdText=fileInput(new URL('../../compiler/unicode/build/ucd_text.rs',import.meta.url));
const publishedConsuming=fileInput(new URL('../../compiler/codegen/c/tests/published_consuming.rs',import.meta.url));
const runtimeDeclarations=fileInput(new URL('./rust-runtime-inputs.json',import.meta.url));
const pathDebt=fileInput(new URL('./rust-runtime-path-debt.json',import.meta.url));
for(const {revision,directory,entry,missing} of [
  {revision:'d45bea84c73d',directory:'compiler/codegen/llvm/src',entry:'lib.rs',missing:'frames.rs'},
  {revision:'4de2eac53614',directory:'compiler/core/tests',entry:'integration_ranges.rs',missing:'read_proven_slots.rs'},
])test(`${revision} needs a Rust runtime reader row for ${missing}`,t=>{
  const root=testScratch(t,'rust-runtime-structure'),archive=join(root,'revision.tar'),env=fixtureEnvironment(t);
  const exported=spawnTest('git',gitArguments(['archive','--output='+archive,revision,'--',directory,declarations]),
    {cwd:fileURLToPath(new URL('../..',import.meta.url)),env,encoding:'utf8'});
  assert.equal(exported.status,0,exported.stderr);
  const extracted=spawnTest('tar',['-xf',archive,'-C',root],{env,encoding:'utf8'});
  assert.equal(extracted.status,0,extracted.stderr);
  const manifest=readRustRuntimeManifest(join(root,declarations));
  manifest.targets=manifest.targets.filter(row=>row.target.source===`${directory}/${entry}`);
  assert.equal(manifest.targets.length,1);
  const target=manifest.targets[0]!.target,source=`${directory}/${missing}`;
  const linkage={packages:[{directory,name:target.name,targets:[target],dependencies:[]}]};
  assert.throws(()=>checkRustRuntimeStructure(root,manifest,[target],linkage), (error: Error)=>{
    const row=error.message.split('\n').find(line=>line.startsWith('  readers: '));
    assert.ok(row,error.message);
    const reader=JSON.parse(row.slice('  readers: '.length));
    assert.equal(reader.source,source);
    manifest.readers!.push(reader);
    return true;
  });
  assert.equal(checkRustRuntimeStructure(root,parseRustRuntimeManifest(manifest),[target],linkage),1);
});

test('a missing Cargo target row can be pasted into the manifest', t=>{
  const root=testScratch(t,'rust-runtime-target'),directory='sample',source=directory+'/tests/integration.rs';
  mkdirSync(join(root,directory,'tests'),{recursive:true});
  writeFileSync(join(root,source),'#[test]\nfn sample() {}\n');
  const target={source,name:'integration',kind:['test'],unitTests:true,doctests:false};
  const linkage={packages:[{directory,name:'sample',targets:[target],dependencies:[]}]};
  const manifest=parseRustRuntimeManifest({version:1,targets:[]});
  assert.throws(()=>checkRustRuntimeStructure(root,manifest,[target],linkage),(error: Error)=>{
    const row=error.message.split('\n').find(line=>line.startsWith('  targets: '));
    assert.ok(row,error.message);
    manifest.targets.push(JSON.parse(row.slice('  targets: '.length)));
    return true;
  });
  assert.equal(checkRustRuntimeStructure(root,parseRustRuntimeManifest(manifest),[target],linkage),1);
});

test('the memory census project must be declared by the Rust reader that names it', t=>{
  const root=testScratch(t,'rust-repository-input'),directory='tooling/cli',entry=directory+'/tests/memory_census.rs';
  const source=readFileSync(memoryCensus,'utf8');
  mkdirSync(join(root,directory,'tests'),{recursive:true});
  writeFileSync(join(root,entry),source);
  const current=readRustRuntimeManifest(fileURLToPath(runtimeDeclarations));
  const row=current.readers!.find(reader=>reader.source===entry)!;
  const target={source:entry,name:'integration',kind:['test']};
  const linkage={packages:[{directory,name:'nts-cli',targets:[target],dependencies:[]}]};
  const manifest={version:1 as const,targets:[{target,declarations:structuredClone(row.declarations)}]};
  assert.equal(checkRustRuntimeStructure(root,manifest,[target],linkage),1);
  manifest.targets[0]!.declarations.assets=manifest.targets[0]!.declarations.assets.filter(asset=>
    !asset.path.endsWith('a-field-behind-an-assertion/tsconfig.json'));
  assert.throws(()=>checkRustRuntimeStructure(root,manifest,[target],linkage),
    /tooling\/cli\/tests\/memory_census\.rs:\d+: undeclared Rust project input tests\/memory\/a-field-behind-an-assertion\/tsconfig\.json/);
  const debt=JSON.parse(readFileSync(pathDebt,'utf8'));
  const readerDebt={version:1 as const,sites:debt.sites.filter((site:{file:string})=>site.file===entry)};
  for(const [replacement,expected] of [
    ['Path::new("./../../tests/memory/a-field-behind-an-assertion")',/Path::new.*\.\/\.\.\/\.\.\/tests\/memory\/a-field-behind-an-assertion/],
    ['std::path::absolute("../../tests/memory/a-field-behind-an-assertion").unwrap()',/std::path::absolute.*\.\.\/\.\.\/tests\/memory\/a-field-behind-an-assertion/],
  ] as const){
    const rawProject=source.replace('repo_input::project("tests/memory/a-field-behind-an-assertion")',replacement);
    assert.notEqual(rawProject,source);
    writeFileSync(join(root,entry),rawProject);
    assert.throws(()=>checkRustRuntimeStructure(root,manifest,[target],linkage,{tracked:repoInputPaths(['tooling/cli/src/bind_gir/cairo-1.0.gir']),checkDebt:raw=>{
      const problems=rustRuntimeDebtProblems(raw,readerDebt,readerDebt);
      if(problems.length)throw Error(problems.join('\n'));
    }}),expected);
  }
});

test('file and directory forms check the reader and differ from project and metadata claims',()=>{
  const file='compiler/core/tests/inputs.rs';
  const {claims,raw,problems}=inspectRustRepoInputs(file,`
    // repo_input::file("tests/not-read");
    let text = r#"repo_input::directory("tests/embedded")"#;
    let include = include_str!("../../../tests/input.ts");
    let file = repo_input::file(r#"tests/input.ts"#,);
    let root = crate::repo_input::directory("tests/population");
    let member = root.join(dynamic_name);
  `);
  assert.deepEqual(raw,[]);
  assert.deepEqual(problems,[]);
  assert.deepEqual(claims.map(({form,path})=>[form,path]),[
    ['file','tests/input.ts'],['directory','tests/population'],
  ]);
  const row:ModuleDeclarations={imports:[],assets:[
    {kind:'file',path:'../../../tests/input.ts'},
    {kind:'membership',path:'../../../tests/population'},
  ]};
  const bound=new Map([[file,row],['compiler/core/tests/other.rs',{imports:[],assets:[
    {kind:'data',path:'../../../tests/population'},
  ]}]]);
  assert.deepEqual(repoInputProblems(claims,bound),[
    `${file}:6: undeclared Rust directory input tests/population; add it to tooling/gate/rust-runtime-inputs.json`,
  ]);
  bound.set(file,{...row,assets:[...row.assets,{kind:'data',path:'../../../tests/population/'}]});
  assert.deepEqual(repoInputProblems(claims,bound),[]);
});

test('a directory population covers descendants of the same reader and respects path components',()=>{
  const file='tooling/cli/tests/build.rs';
  const current=readRustRuntimeManifest(fileURLToPath(runtimeDeclarations));
  const row=current.readers!.find(reader=>reader.source===file)!;
  const population=row.declarations.assets.find(asset=>
    asset.kind==='data'&&asset.path.replace(/\/$/,'').endsWith('/tests/workspace'))!;
  assert.ok(population);
  const claimsFor=(path:string)=>inspectRustRepoInputs(file,`repo_input::directory("${path}")`).claims;
  const declarations=new Map([[file,{imports:[],assets:[population]}]]);
  assert.deepEqual(repoInputProblems(claimsFor('tests/workspace/apps'),declarations),[]);
  assert.match(repoInputProblems(claimsFor('tests/workspace-other/apps'),declarations)[0]!,/undeclared Rust directory input/);
});

test('a construction allowance cannot pay for a filesystem read of the same path',()=>{
  const file='tooling/cli/tests/memory_census.rs';
  const source=readFileSync(memoryCensus,'utf8');
  const before=inspectRustRepoInputs(file,source).raw;
  const replacement=source.replace('.join("../config");','.join("..").join("config");\n    assert!(std::fs::read_dir("../config").is_ok());');
  assert.notEqual(replacement,source);
  const after=inspectRustRepoInputs(file,replacement).raw;
  const inventory={version:1 as const,sites:before.map(site=>({...site,count:1}))};
  assert.deepEqual(rustRuntimeDebtProblems(before,inventory,inventory),[]);
  assert.ok(rustRuntimeDebtProblems(after,inventory,inventory).some(problem=>
    /use repo_input for repository-path: .*read_dir.*\.\.\/config/.test(problem)));
});

test('a direct Cargo package-relative read is audited through its harness',t=>{
  const root=testScratch(t,'rust-repository-input'),directory='tooling/cli';
  const entry=directory+'/tests/integration.rs',file=directory+'/tests/memory_census.rs';
  const source=readFileSync(memoryCensus,'utf8');
  mkdirSync(join(root,directory,'tests'),{recursive:true});
  writeFileSync(join(root,entry),'mod memory_census;');
  const target={source:entry,name:'integration',kind:['test']};
  const linkage={packages:[{directory,name:'nts-cli',targets:[target],dependencies:[]}]};
  const current=readRustRuntimeManifest(fileURLToPath(runtimeDeclarations));
  const row=current.readers!.find(reader=>reader.source===file)!;
  const manifest={version:1 as const,targets:[{target,declarations:{imports:[],assets:[]}}],readers:[row]};
  const debt=JSON.parse(readFileSync(pathDebt,'utf8'));
  const readerDebt={version:1 as const,sites:debt.sites.filter((site:{file:string})=>site.file===file)};
  assert.ok(readFileSync(cairoGir).length);
  const options={
    tracked:repoInputPaths([directory+'/src/bind_gir/cairo-1.0.gir']),
    checkDebt:(raw:Parameters<typeof rustRuntimeDebtProblems>[0])=>{
      const problems=rustRuntimeDebtProblems(raw,readerDebt,readerDebt);
      if(problems.length)throw Error(problems.join('\n'));
    },
  };
  writeFileSync(join(root,file),source);
  assert.equal(checkRustRuntimeStructure(root,manifest,[target],linkage,options),1);
  for(const {marker,added,expected} of [
    {
      marker:'    let project = repo_input::project("tests/memory/traversal");',
      added:'    assert!(std::fs::read_to_string("src/bind_gir/cairo-1.0.gir").is_ok());',
      expected:/memory_census\.rs:\d+: use repo_input for repository-path: .*read_to_string.*tooling\/cli\/src\/bind_gir\/cairo-1\.0\.gir/,
    },
    {
      marker:'    let driver = root.join("driver.c");',
      added:'    std::fs::copy("src/bind_gir/cairo-1.0.gir", root.join("cairo.gir")).unwrap();',
      expected:/memory_census\.rs:\d+: use repo_input for repository-path: .*std::fs::copy.*tooling\/cli\/src\/bind_gir\/cairo-1\.0\.gir/,
    },
  ]){
    const changed=source.replace(marker,marker+'\n'+added);
    assert.notEqual(changed,source);
    writeFileSync(join(root,file),changed);
    assert.throws(()=>checkRustRuntimeStructure(root,manifest,[target],linkage,options),expected);
  }
});

test('a text array can use a tracked path as a separator while an indexed path is audited',()=>{
  const file='tooling/cli/tests/memory_census.rs';
  const source=readFileSync(memoryCensus,'utf8');
  const marker='    let project = repo_input::project("tests/memory/a-field-behind-an-assertion");';
  const changed=source.replace(marker,marker+`
    let message = ["reading ", " failed"].join("src/bind_gir/cairo-1.0.gir");
    assert!(message.ends_with(" failed"));
    let text = (&["reading ", " failed"]).join("src/bind_gir/cairo-1.0.gir");
    let text = vec!["reading ", " failed"].join("src/bind_gir/cairo-1.0.gir");
    let message = match flags.first() {
        Some(_) => ["reading ", " failed"].join("src/bind_gir/cairo-1.0.gir"),
        None => String::new(),
    };
    assert!(message.ends_with(" failed"));
    let path = roots[0].join("src/bind_gir/cairo-1.0.gir");
    let path = Vec::<PathBuf>::new()[0].join("src/bind_gir/cairo-1.0.gir");
  `);
  assert.notEqual(changed,source);
  const input='tooling/cli/src/bind_gir/cairo-1.0.gir';
  const context={tracked:new Set([input]),packages:new Set(['tooling/cli'])};
  const {raw,problems}=inspectRustRepoInputs(file,changed,context);
  assert.deepEqual(problems,[]);
  const paths=raw.filter(site=>site.expression.endsWith(input));
  assert.deepEqual(paths.map(site=>changed.split('\n')[site.line-1]?.trim()),[
    'let path = roots[0].join("src/bind_gir/cairo-1.0.gir");',
    'let path = Vec::<PathBuf>::new()[0].join("src/bind_gir/cairo-1.0.gir");',
  ]);
});

test('a test-only mount audits helpers and nested external mounts',t=>{
  const root=testScratch(t,'rust-repository-input'),directory='compiler/unicode';
  const entry=directory+'/src/lib.rs',file=directory+'/src/build_guards.rs';
  const library=readFileSync(unicodeLibrary,'utf8');
  const mount='#[cfg(test)]\nmod build_guards;';
  assert.ok(library.includes(mount));
  const helper=readFileSync(unicodeBuildGuards,'utf8');
  const start='fn recursive(head: usize, tail: usize) -> Ucd {';
  assert.ok(helper.includes(start));
  const read='assert!(std::fs::read_to_string("../../tooling/cli/src/bind_gir/cairo-1.0.gir").is_ok());';
  // Keep the real test gate and helper, with a staged child to exercise
  // propagation through an inline module and a second external mount.
  const nested=directory+'/src/build_guards/inline/nested.rs';
  const child='mod inline { mod nested; }';
  mkdirSync(join(root,directory,'src/build_guards/inline'),{recursive:true});
  mkdirSync(join(root,directory,'build'));
  writeFileSync(join(root,entry),mount);
  writeFileSync(join(root,file),helper.replace(start,start+'\n'+read)+'\n'+child);
  writeFileSync(join(root,directory,'build/normalization.rs'),readFileSync(unicodeBuildNormalization));
  writeFileSync(join(root,directory,'build/ucd_text.rs'),readFileSync(unicodeUcdText));
  writeFileSync(join(root,nested),'fn helper() {\n'+read+'\n}');
  const target={source:entry,name:'nts_unicode',kind:['lib']};
  const linkage={packages:[{directory,name:'nts-unicode',targets:[target],dependencies:[]}]};
  const current=readRustRuntimeManifest(fileURLToPath(runtimeDeclarations));
  const reader=current.readers!.find(row=>row.source===file)!;
  assert.deepEqual(reader.declarations,{imports:[],assets:[]});
  const buildReaders=current.readers!.filter(row=>row.source.startsWith(directory+'/build/'));
  const manifest={version:1 as const,targets:[{target,declarations:{imports:[],assets:[]}}],readers:[
    ...buildReaders,reader,{source:nested,declarations:{imports:[],assets:[]}},
  ]};
  const empty={version:1 as const,sites:[]};
  const options={tracked:repoInputPaths(['tooling/cli/src/bind_gir/cairo-1.0.gir']),checkDebt:(raw:Parameters<typeof rustRuntimeDebtProblems>[0])=>{
    const problems=rustRuntimeDebtProblems(raw,empty,empty);
    if(problems.length)throw Error(problems.join('\n'));
  }};
  assert.throws(()=>checkRustRuntimeStructure(root,manifest,[target],linkage,options),error=>{
    assert.ok(error instanceof Error);
    assert.match(error.message,/build_guards\.rs:\d+: use repo_input.*cairo-1\.0\.gir/);
    assert.match(error.message,/inline\/nested\.rs:\d+: use repo_input.*cairo-1\.0\.gir/);
    return true;
  });
  writeFileSync(join(root,entry),'#[cfg(any(test, feature = "other"))]\nmod build_guards;');
  assert.equal(checkRustRuntimeStructure(root,manifest,[target],linkage,options),1);
});

test('a formatted path allowance includes the arguments that build it',()=>{
  const file='compiler/codegen/c/tests/published_consuming.rs';
  const source=readFileSync(publishedConsuming,'utf8');
  const rewritten=source.replace(/let expected =\s+std::fs::read_to_string\(root\.join\(format!\("tests\/memory\/\{name\}\/expected"\)\)\)\.unwrap\(\);/,
    `let [expected, extra] = [name, "a-field-behind-an-assertion"].map(|oracle|
        std::fs::read_to_string(root.join(format!("tests/memory/{name}/expected", name = oracle))).unwrap());
        assert!(extra.starts_with("ideal "));`);
  assert.notEqual(rewritten,source);
  const debt=JSON.parse(readFileSync(pathDebt,'utf8'));
  const formatSite=(site:{file:string;expression:string})=>site.file===file&&site.expression.includes('tests/memory/{name}/expected');
  const readerDebt={version:1 as const,sites:debt.sites.filter(formatSite)};
  const before=inspectRustRepoInputs(file,source).raw.filter(formatSite);
  const after=inspectRustRepoInputs(file,rewritten).raw.filter(formatSite);
  assert.equal(before.length,1);
  assert.deepEqual(rustRuntimeDebtProblems(before,readerDebt,readerDebt),[]);
  assert.ok(rustRuntimeDebtProblems(after,readerDebt,readerDebt).some(problem=>
    /use repo_input for repository-path: .*tests\/memory\/\{name\}\/expected.*name = oracle/.test(problem)));
});

test('only explicit path operands give path meaning to strings and format templates',()=>{
  const file='tooling/cli/tests/memory_census.rs';
  const source=`
    let project = repo_input::project("tests/memory/a-field-behind-an-assertion");
    let expected = "tests/memory/a-field-behind-an-assertion";
    assert!(project.to_string_lossy().ends_with(expected));
    let label = format!("tests/{label}");
    let executable = Command::new("../../tooling/gate/pinned.sh");
    let text = std::fs::read_to_string(&format!("./tests/{name}"));
    let _ = Path::new(&render_diagnostic("tests/plain-text"));
  `;
  const {claims,raw,problems}=inspectRustRepoInputs(file,source);
  assert.equal(claims.length,1);
  assert.deepEqual(problems,[]);
  assert.deepEqual(raw.map(site=>site.line),[6,7]);
  assert.match(raw[0]!.expression,/Command::new.*pinned\.sh/);
  assert.match(raw[1]!.expression,/read_to_string.*tests\/\{name\}/);
});

test('the raw path ratchet refuses new and retired sites and literal calls cannot be aliased',()=>{
  const file='compiler/core/tests/inputs.rs';
  const {claims,raw,problems}=inspectRustRepoInputs(file,`
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/input.ts");
    let source = std::fs::read_to_string("tests/input.ts");
    let path = "tests/another.ts";
    let formatted = format!("tests/{name}");
    let illegal = repo_input::file(dynamic_name);
    use crate::repo_input as alias;
  `);
  assert.deepEqual(claims,[]);
  assert.equal(problems.length,2);
  assert.match(problems[0]!,/needs one literal/);
  assert.match(problems[1]!,/directly/);
  assert.deepEqual(raw.map(site=>site.kind),[
    'manifest-directory','repository-path','repository-path',
  ]);
  const empty={version:1 as const,sites:[]};
  const result=rustRuntimeDebtProblems(raw,empty,empty);
  assert.match(result[0]!,/inputs\.rs:2: use repo_input for manifest-directory/);
  const fileDebt={version:1 as const,sites:raw.map(({file,kind,expression})=>({file,kind,expression,count:1}))};
  assert.deepEqual(rustRuntimeDebtProblems(raw,fileDebt,fileDebt),[]);
  assert.match(rustRuntimeDebtProblems([],fileDebt,fileDebt)[0]!,/retired Rust repository path debt/);
  assert.match(rustRuntimeDebtProblems([],fileDebt,empty)[0]!,/unauthorized Rust repository path debt/);
});
