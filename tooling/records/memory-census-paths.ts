// Pure census record names: the store and one program's record, without the
// census's inputs, so a reader of names (a culprit revert's inverse) does not
// take the census's whole input closure. memory-census.ts declares the store
// it reads and checks it is this one.
import assert from 'node:assert/strict';

/** The census store, repository-relative. */
export const CENSUS_STORE='results/memory-census';
/** A memory-group program's name, as its benchmark directory is named. */
export const CENSUS_PROGRAM=/^[a-z0-9]+(?:-[a-z0-9]+)*$/;
export const censusRecord=(name:string)=>{assert.match(name,CENSUS_PROGRAM);return `${CENSUS_STORE}/${name}.json`;};
