import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { Engine, packEvidence, mapCeWinnerToEvidence, InvalidArgumentError } from "../src/index.js";
import type { ResolvedEvidenceV1, EvidencePackInput, SearchHit, CeHitObservation } from "../src/index.js";
import { freshDbPath } from "./helpers.js";
function resolved(body: string): ResolvedEvidenceV1 { return {schemaVersion:1,logicalId:"doc",artifactRevisionId:"artifact-1",sourceId:"source-1",sourceVersionId:"version-1",sourceRevisionId:"revision-1",locator:{kind:"whole_body"},canonicalSourceBody:body,evidenceText:body,canonicalSourceHash:createHash("sha256").update(body).digest("hex"),effectiveValidAt:1,artifactLifecycle:{kind:"node",state:"active",superseded:false,validAtEffective:null},sourceLifecycleState:"active",projectionOrigin:{schemaVersion:1,artifactClass:"node",representativeArm:"text",projectionGenerationId:"generation",graphOrigin:null},retrievalContribution:{schemaVersion:1,vectorRank:null,textRank:1,graphRank:null,fusedScore:.1,ceScore:null,blendedScore:.1,importance:null,confidence:null},dependency:null}; }
function item(body: string): EvidencePackInput { return {evidenceRef:"opaque-ref",resolved:resolved(body)}; }
test("exact Unicode source map and full framing budget match Rust/Python literals",()=>{
 const packed=packEvidence([{...item("Aé😀Z"),selection:{kind:"utf8_bytes",startInclusive:"1",endExclusive:"7"}}],{budgetBytes:11});
 assert.equal(packed.text,"[e1]\né😀");assert.equal(packed.bytesUsed,11);
 const entry=packed.entries[0];assert.equal(entry.status,"emitted");if(entry.status!=="emitted")throw Error("not emitted");
 assert.deepEqual([entry.label,entry.sourceStartByte,entry.sourceEndByte,entry.renderedStartByte,entry.renderedEndByte],["e1","1","7",5,11]);
 const omitted=packEvidence([item("too long"),item("é"),item("")],{budgetBytes:7});assert.equal(omitted.text,"[e2]\né");assert.deepEqual(omitted.entries.map(e=>e.status),["budget_exceeded","emitted","empty_span"]);
 const duplicate=item("x");assert.equal(packEvidence([duplicate,duplicate],{budgetBytes:14}).text,"[e1]\nx\n\n[e2]\nx");assert.equal(packEvidence([],{budgetBytes:1}).bytesUsed,0);
});
test("bounded arity/source/Unicode/numeric admission fails closed",()=>{
 assert.throws(()=>packEvidence(Array(51).fill(item("x")),{budgetBytes:1}),InvalidArgumentError);
 for(const budget of [0,1.5,65537,Number.MAX_SAFE_INTEGER+1])assert.throws(()=>packEvidence([],{budgetBytes:budget}),InvalidArgumentError);
 assert.throws(()=>packEvidence([{...item("x"),evidenceRef:"\ud800"}],{budgetBytes:1}),InvalidArgumentError);
 assert.throws(()=>packEvidence([{...item("x"),resolved:{...resolved("x"),evidenceText:"fake"}}],{budgetBytes:1}),InvalidArgumentError);
 for(const start of ["00","18446744073709551616","-1"])assert.throws(()=>packEvidence([{...item("é"),selection:{kind:"utf8_bytes",startInclusive:start,endExclusive:"2"}}],{budgetBytes:7}),InvalidArgumentError);
});
test("CE adapter maps verified exact bytes and refuses revision/body/fallback mismatch",()=>{
 const source={...resolved("Aé😀Z"),locator:{kind:"utf8_bytes" as const,startInclusive:"1",endExclusive:"7"},evidenceText:"é😀"};
 const hit:SearchHit={id:{space:"logical",value:"doc"},kind:"doc",body:"é😀",score:1,branch:"text",sourceId:null,ceScore:.5};
 const observation:CeHitObservation={resultIndex:0,recordId:"l:doc",recordVersion:"opaque-version",entityClass:"node",rawLogit:0,ceScore:.5,status:"measured",winnerSpan:{startByte:0,endByte:2,bodySha256:createHash("sha256").update("é😀").digest("hex")}};
 const sidecar={schemaVersion:1 as const,resultIndex:0,artifactRevisionId:"artifact-1",evidenceRef:"ref"};
 assert.deepEqual(mapCeWinnerToEvidence(hit,observation,sidecar,source),{status:"mapped",sourceStartByte:"1",sourceEndByte:"3"});
 assert.deepEqual(mapCeWinnerToEvidence(hit,{...observation,status:"failed_fallback"},sidecar,source),{status:"unmappable",reason:"winner_unavailable"});
 assert.deepEqual(mapCeWinnerToEvidence(hit,observation,{...sidecar,artifactRevisionId:"stale"},source),{status:"unmappable",reason:"identity_mismatch"});
 const changed={...hit,body:"different"};const observed={...observation,winnerSpan:{startByte:0,endByte:2,bodySha256:createHash("sha256").update("different").digest("hex")}};
 assert.deepEqual(mapCeWinnerToEvidence(changed,observed,sidecar,source),{status:"unmappable",reason:"body_mismatch"});
});
test("real frozen resolver duplicate inputs package exactly and erasure refuses",async()=>{
 const engine=await Engine.open(freshDbPath(),{useDefaultEmbedder:false});
 try{
  await engine.write([{kind:"doc",body:"wombat é😀",sourceId:"pack-source",logicalId:"doc",provenance:{schemaVersion:1,role:"canonical",artifactRevisionId:"pack-revision",sourceVersionId:"pack-version"}}]);
  const context=await engine.freezeReadContext({schemaVersion:1,view:{},eligibility:{}});
  const found=await engine.searchWithEvidence({schemaVersion:1,query:"wombat",context});const reference=found.evidence[0].evidenceRef;
  const request={schemaVersion:1 as const,evidenceRefs:[reference,reference],context};const items=await engine.resolveEvidenceMany(request);
  const inputs=items.flatMap((entry)=>entry.status==="resolved"?[{evidenceRef:reference,resolved:entry.resolved}]:[]);
  assert.equal(packEvidence(inputs,{budgetBytes:100}).text,"[e1]\nwombat é😀\n\n[e2]\nwombat é😀");
  await engine.eraseSource("pack-source");
  try {const refused=await engine.resolveEvidenceMany(request);assert.ok(refused.every(entry=>entry.status==="refused"));}catch(error){assert.match(String(error),/evidence|unavailable/i);}
 }finally{await engine.close();}
});
test("plain malformed nested carriers and primitive status refuse before serialization",()=>{
 const source=resolved("é😀");
 const hit:SearchHit={id:{space:"logical",value:"doc"},kind:"doc",body:"é😀",score:1,branch:"text",sourceId:null,ceScore:.5};
 const observed:CeHitObservation={resultIndex:0,recordId:"l:doc",recordVersion:"opaque",entityClass:"node",rawLogit:0,ceScore:.5,status:"measured",winnerSpan:null};
 const side={schemaVersion:1 as const,resultIndex:0,artifactRevisionId:"artifact-1",evidenceRef:"ref"};
 assert.throws(()=>packEvidence([{evidenceRef:"ref",resolved:{...source,projectionOrigin:null} as unknown as ResolvedEvidenceV1}],{budgetBytes:8}),InvalidArgumentError);
 assert.throws(()=>mapCeWinnerToEvidence({...hit,id:null} as unknown as SearchHit,observed,side,source),InvalidArgumentError);
 assert.throws(()=>mapCeWinnerToEvidence(hit,{...observed,winnerSpan:{}} as CeHitObservation,side,source),InvalidArgumentError);
 let serialized=false;const status={toJSON(){serialized=true;throw Error("must not serialize malformed status");}};
 assert.throws(()=>mapCeWinnerToEvidence(hit,{...observed,status} as unknown as CeHitObservation,side,source),InvalidArgumentError);
 assert.equal(serialized,false);
});

test("caller getter exceptions remain caller exceptions",()=>{
 const failure=Error("caller getter failure");const source=resolved("x");
 Object.defineProperty(source,"projectionOrigin",{get(){throw failure;}});
 assert.throws(()=>packEvidence([{evidenceRef:"ref",resolved:source}],{budgetBytes:8}),(error)=>error===failure);
});
