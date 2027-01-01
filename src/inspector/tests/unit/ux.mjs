import test from 'node:test';
import assert from 'node:assert/strict';
import * as comparison from '../../assets/comparison.mjs';
const origin=(cursor='9007199254740993',revision='r1',cls='node')=>({handle:'unrelated-handle',record:{class:cls,write_cursor:cursor,revision_id:revision,logical_id:'same label'}});
const entry=(native,origins=[origin()],session='session',database='db')=>({key:native,identity:[database,session,native],origins,item:{},rank:'7',value:'0.5'});
test('exact canonical correspondence is separate from native membership and preserves independent entries',()=>{
 const A=[entry('body')],B=[entry('bm25f')];
 const groups=comparison.canonicalCorrespondence?.(A,B)??new Map();
 assert.equal(groups.size,1,'same admitted exact canonical revision must expose a separate correspondence');
 const group=[...groups.values()][0];assert.equal(group.A[0],A[0]);assert.equal(group.B[0],B[0]);
 assert.equal(comparison.comparisonPage(A,B,{mode:'intersection'}).total,0);
 assert.equal(comparison.comparisonPage(A,B).total,2);
 for(const other of [entry('different',[origin('9007199254740992')]),entry('revision',[origin(undefined,'r2')]),entry('class',[origin(undefined,'r1','edge')]),entry('session',[origin()],'other'),entry('database',[origin()],'session','other'),entry('unknown',[origin(undefined,null)]),entry('many',[origin(),origin('2')]),entry('withheld',[{...origin(),metadataOnly:true}]),entry('missing',[])])assert.equal(comparison.canonicalCorrespondence(A,[other]).size,0);
 for(let n=1;n<=24;n++){
  const many=Array.from({length:n},(_,i)=>entry('window-'+i));const result=comparison.canonicalCorrespondence(many,B);
  assert.equal(result.size,1);assert.equal([...result.values()][0].A.length,n);assert.equal(comparison.comparisonPage(many,B).total,n+1);
 }
});

import {propertyChoices} from '../../assets/presentation.mjs';
test('property choices accept default tokenizer and exact CSV roles but refuse incomplete or edge-only declarations',()=>{
 const p={name:'title',name_bytes:'5',name_complete:true,entity_class:'node',roles:'filterable,searchable',roles_bytes:'21',recorded_tokenizer:'',tokenizer_bytes:'0'};
 assert.deepEqual(propertyChoices({projections:[p]}),['title']);
 const legacy={name:'legacy',name_bytes:'6',name_complete:true,roles:'filterable,searchable',roles_bytes:'21',recorded_tokenizer:'',tokenizer_bytes:'0'};
 assert.deepEqual(propertyChoices({projections:[legacy]}),['legacy']);
 for(const change of [{entity_class:'edge'},{recorded_tokenizer:null,tokenizer_bytes:null},{name_complete:false},{name_bytes:'5000'},{roles_bytes:'4'},{roles:'filterable',roles_bytes:'10'},{tokenizer_bytes:'20'}])assert.deepEqual(propertyChoices({projections:[{...p,...change}]}),[]);
 assert.deepEqual(propertyChoices({evicted:true,projections:[p]}),[]);
});

import * as presentation from '../../assets/presentation.mjs';
test('UTC display uses exact declared epoch units and leaves unknown values unformatted',()=>{
 assert.equal(presentation.epochUTC?.('1700000000')??null,'2023-11-14T22:13:20.000Z');
 assert.equal(presentation.epochUTC('1700000000123','milliseconds'),'2023-11-14T22:13:20.123Z');
 assert.equal(presentation.epochUTC('0'),'1970-01-01T00:00:00.000Z');
 assert.equal(presentation.epochUTC('-1'),'1969-12-31T23:59:59.000Z');
 for(const value of ['9007199254740993','8640000000001','1.2','unknown','',null])assert.equal(presentation.epochUTC(value),null);
 for(let value=-3000;value<=3000;value+=37)assert.equal(Date.parse(presentation.epochUTC(String(value))),value*1000);
});

test('read-only posture and WAL health formatters handle absent, empty, active, and warning states',()=>{
 assert.equal(typeof presentation.formatPosture,'function','formatPosture must be exported');
 assert.equal(typeof presentation.formatWalHealth,'function','formatWalHealth must be exported');
 assert.equal(presentation.formatPosture({is_readonly:true,immutable:false}),'Read-only (coexists with active writer)');
 assert.equal(presentation.formatPosture({is_readonly:true,immutable:true}),'Read-only immutable');

 const absent=presentation.formatWalHealth({wal_exists:false,wal_bytes:0,wal_warning_threshold_bytes:67108864,wal_growth_warning:false});
 assert.equal(absent.summary,'0 B (no -wal sidecar)');
 assert.equal(absent.warning,false);
 assert.equal(absent.warningText,null);

 const empty=presentation.formatWalHealth({wal_exists:true,wal_bytes:0,wal_warning_threshold_bytes:67108864,wal_growth_warning:false});
 assert.equal(empty.summary,'0 B (-wal present, empty)');
 assert.equal(empty.warning,false);
 assert.equal(empty.warningText,null);

 const active=presentation.formatWalHealth({wal_exists:true,wal_bytes:4194304,wal_warning_threshold_bytes:67108864,wal_growth_warning:false});
 assert.match(active.summary,/4\.0 MiB/);
 assert.match(active.summary,/64\.0 MiB/);
 assert.equal(active.warning,false);

 const warn=presentation.formatWalHealth({wal_exists:true,wal_bytes:75497472,wal_warning_threshold_bytes:67108864,wal_growth_warning:true});
 assert.match(warn.summary,/72\.0 MiB/);
 assert.match(warn.summary,/64\.0 MiB/);
 assert.equal(warn.warning,true);
 assert.match(warn.warningText,/WAL|checkpoint|Litestream/i);
});

test('telemetry and predicate draft helpers format counters, histograms, and validate JSON drafts',()=>{
 assert.equal(typeof presentation.formatMetricsCounter,'function','formatMetricsCounter must be exported');
 assert.equal(typeof presentation.formatHistogramSummary,'function','formatHistogramSummary must be exported');
 assert.equal(typeof presentation.parsePredicateDraft,'function','parsePredicateDraft must be exported');

 assert.equal(presentation.formatMetricsCounter(0),'0');
 assert.equal(presentation.formatMetricsCounter(42),'42');
 assert.equal(presentation.formatMetricsCounter(null),'Redacted (scoped session — D01)');
 assert.equal(presentation.formatMetricsCounter(undefined),'unavailable');

 assert.equal(
  presentation.formatHistogramSummary({count:0,sum_us:0,max_us:0,p50_us:null,p95_us:null,p99_us:null}),
  'count 0 · no samples',
 );
 assert.equal(
  presentation.formatHistogramSummary({count:5,sum_us:200,max_us:120,p50_us:64,p95_us:128,p99_us:128}),
  'count 5 · max 120 us · p50 <= 64 us · p95 <= 128 us · p99 <= 128 us',
 );

 assert.deepEqual(presentation.parsePredicateDraft(''),{ok:true,value:[]});
 assert.deepEqual(presentation.parsePredicateDraft('   '),{ok:true,value:[]});
 assert.deepEqual(
  presentation.parsePredicateDraft('[{"key":"tier","op":"eq","value":"gold"}]'),
  {ok:true,value:[{key:'tier',op:'eq',value:'gold'}]},
 );
 assert.equal(presentation.parsePredicateDraft('{not-json').ok,false);
 assert.equal(presentation.parsePredicateDraft('{"key":"tier","op":"eq","value":"gold"}').ok,false);
 assert.equal(presentation.parsePredicateDraft('["not-an-object"]').ok,false);
});

test('vector retention and chunk hygiene formatters surface Schema 42 metrics accurately',()=>{
 assert.equal(presentation.formatVectorRetention('active_only'),'active_only (active heads only)');
 assert.equal(presentation.formatVectorRetention('all_revisions'),'all_revisions (all revisions)');
 assert.equal(presentation.formatVectorRetention(undefined),'all_revisions (all revisions)');

 const summary=presentation.formatVectorChunks({
  total_chunks:5,
  chunks_with_active_heads:4,
  live_vectors:14,
  active_head_vectors:13,
  non_active_live_vectors:1,
  dead_slots:3,
 });
 assert.deepEqual(summary,{
  chunksRatio:'4 / 5',
  liveVectors:'14',
  activeHeadVectors:'13',
  nonActiveLiveVectors:'1',
  deadSlots:'3',
 });
});

test('workspace and filtered export formatters dedupe handles and summarize receipts cleanly',()=>{
 assert.equal(presentation.formatBookmarkStatus('valid'),'valid');
 assert.equal(presentation.formatBookmarkStatus('changed'),'changed');
 assert.equal(presentation.formatBookmarkStatus('withheld_or_missing'),'withheld_or_missing');
 assert.equal(presentation.formatBookmarkStatus('needs_revalidate'),'needs_revalidate');

 const summary=presentation.formatFilteredExportSummary({
  status:'complete',
  format:'csv',
  rows_exported:3,
  withheld_rows:1,
  bytes_written:'2048',
  truncated:false,
  csv_formula_neutralized:true,
  path:'/tmp/out.csv',
 });
 assert.match(summary,/Export complete \(csv\): 3 rows exported, 1 withheld, 2\.0 KiB/);
 assert.match(summary,/CSV formulas neutralized/);

 const handles=presentation.dedupeExportHandles([
  {origin:{targets:[{handle:'h1'},{handle:'h2'}]}},
  {origin:{targets:[{handle:'h2'},{handle:'h3'}]}},
  {handle:'h1'},
  {handle:'h4'},
 ],3);
 assert.deepEqual(handles,['h1','h2','h3']);
});
