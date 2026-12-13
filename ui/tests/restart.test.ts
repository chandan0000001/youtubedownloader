import { test } from 'node:test';
import assert from 'node:assert/strict';
import { restartAndReconnect } from '../src/utils/restart.ts';
const base = {previousVersion:'0.1.6',expectedVersion:'0.1.7',request:async()=>{},pause:async()=>{},attempts:3};
test('restart reconnects after temporary outage and exact installed version activation',async()=>{let calls=0;await restartAndReconnect({...base,probe:async()=>{calls++;if(calls<3)throw new Error('offline');return {version:'0.1.7'};}});assert.equal(calls,3);});
test('old process and unexpected version cannot trigger false restart success',async()=>{let calls=0;await assert.rejects(restartAndReconnect({...base,probe:async()=>({version:++calls===1?'0.1.8':'0.1.6'})}),/not reconnected/);assert.equal(calls,3);});
test('denied active-download restart does not poll or retry the mutation',async()=>{let probes=0,requests=0;await assert.rejects(restartAndReconnect({...base,request:async()=>{requests++;throw new Error('active downloads');},probe:async()=>{probes++;return {version:'0.1.7'};}}),/active downloads/);assert.equal(requests,1);assert.equal(probes,0);});
test('network failure is bounded and leaves manual recovery available',async()=>{let calls=0;await assert.rejects(restartAndReconnect({...base,probe:async()=>{calls++;throw new Error('offline');}}),/manually/);assert.equal(calls,3);});
test('same-version rebuild waits until the verified restart marker clears',async()=>{let calls=0;await restartAndReconnect({...base,previousVersion:'0.1.7',probe:async()=>({version:'0.1.7',restart_required:++calls<3})});assert.equal(calls,3);});
