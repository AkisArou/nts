/** Shared machine-message emitter for tests that replace the Cargo executable. */
export const fixtureCargoEvidence=`
const fixturePackageId='fixture';
const fixtureManifest=process.cwd()+'/Cargo.toml';
const fixtureTarget=(name,kind)=>({name,kind:[kind],src_path:process.cwd()+'/src/'+name+'.rs'});
function fixtureMetadata(targets) {
  const packages=[{id:fixturePackageId,manifest_path:fixtureManifest,targets}];
  console.log(JSON.stringify({packages,resolve:{nodes:[{id:fixturePackageId}]}}));
}
function fixtureArtifact(target,file,{executable=null,test=false,fresh=false}={}) {
  console.log(JSON.stringify({reason:'compiler-artifact',package_id:fixturePackageId,manifest_path:fixtureManifest,
    target,filenames:[file],executable,profile:{test,debuginfo:0},fresh}));
}
`;
