import assert from 'node:assert/strict';
import {oracleProgramInputsSha256} from './oracle-program-case-inputs.ts';
import observations from './oracle-program-observations.json' with {type:'json'};

assert.equal(observations.inputsSha256,oracleProgramInputsSha256(),
  'oracle Program observation inputs changed. Regenerate with oracle-program-observations.ts --record.');

export default observations;
