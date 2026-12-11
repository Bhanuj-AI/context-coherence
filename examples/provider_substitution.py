"""Compare two reviewed local providers using the same host contract.

Run: python examples/provider_substitution.py with expression-provider and
Wasmtime-enabled native features and the wasmtime Python dependency installed.
Both implementations execute synthetic sum and conditional workloads. JSON
reports consumed inputs, execution counts, and plans after input changes. Provider
installation and source version/byte bindings remain the host's trust decisions.
"""
from collections import Counter
import json
import struct

from co2 import Coherence,PlanAction
from co2.runtime import ProviderAuthority,ResourceSnapshot
from co2.integrations.bounded_expression import expression_installation,PROFILE
from co2.integrations.wasmtime import wasmtime_installation

def demonstration():
 """Run the same synthetic workloads with two independently enrolled providers.

    Return observed dependency sets, plan dispositions, and actual run counts.
    Requires native expression and Wasmtime providers and the Wasmtime package.
 """
 import wasmtime
 c=Coherence();a=ProviderAuthority(c);counts=Counter();published=[];results={}
 definitions=[('expression',expression_installation(),PROFILE,
  b'(add (read 0) (mul (const 2) (read 1)))',b'(if-positive (read 0) (read 1) (read 2))',lambda n:str(n).encode(),lambda b:int(b)),
 ('wasmtime',wasmtime_installation(),'co2-local-broker-i64/2',
  bytes(wasmtime.wat2wasm('''(module(import "input" "read"(func $r(param i32)(result i64)))(func(export "run")(result i64)i32.const 0 call $r i32.const 1 call $r i64.const 2 i64.mul i64.add))''')),
  bytes(wasmtime.wat2wasm('''(module(import "input" "read"(func $r(param i32)(result i64)))(func(export "run")(result i64)i32.const 0 call $r i64.const 0 i64.gt_s if(result i64)i32.const 1 call $r else i32.const 2 call $r end))''')),
  lambda n:struct.pack('<q',n),lambda b:struct.unpack('<q',b)[0])]
 # Each provider is enrolled separately; input bytes must match host versions.
 for name,installation,profile,sum_code,branch_code,encode,decode in definitions:
  p=a.enroll(installation,name,configuration_version='deployment1',profiles=[profile]);values={}
  # Bind each synthetic value to the source version registered with Co2.
  def put(n,version,value):
   key=f'{name}/{n}';c.register_resource(key,version);values[n]=(version,encode(value))
  for n,v in [('a',7),('b',4),('unread',90),('cond',1)]:put(n,'v1',v)
  # Prepare captures granted inputs; execute yields evidence; admit publishes.
  def run(node,code,names):
   prepared=p.prepare(f'{name}/{node}',code,profile=profile,resources=[ResourceSnapshot(f'{name}/{n}',*values[n]) for n in names]);counts[name]+=1
   proof=p.execute(prepared);record=a.admit(prepared,proof);published.append(record);return record
  def action(node):return next(s.action for s in c.plan().steps if s.computation==f'{name}/{node}')
  # Changing a granted but unread input preserves the admitted sum; changing
  # a consumed input requires new execution and admission.
  first=run('sum',sum_code,('a','b','unread'));assert decode(first.artifact.value)==15
  put('unread','v2',91);assert action('sum') is PlanAction.REUSE;unread_count=counts[name]
  put('a','v2',8);assert action('sum') is PlanAction.RECOMPUTE;run('sum',sum_code,('a','b','unread'))
  # Changing the condition changes which branch input is subsequently consumed.
  before=run('branch',branch_code,('cond','a','b'));put('cond','v2',-1);assert action('branch') is PlanAction.RECOMPUTE
  after=run('branch',branch_code,('cond','a','b'));put('a','v3',9);assert action('branch') is PlanAction.REUSE
  results[name]={'implementation':installation.implementation,'initial_value':decode(first.artifact.value),
   'output_bytes':len(first.artifact.value),'unread_action':'reuse','executions_after_unread_change':unread_count,
   'previous_branch_action':'reuse','before':[x.dependency.id for x in before.provenance.evidence.accesses],
   'after':[x.dependency.id for x in after.provenance.evidence.accesses],'actual_executions':counts[name]}
 return {'spi_version':'1.0','providers':results,'total_executions':sum(counts.values()),'published_artifacts':len(published),'plans_from_co2':True}
if __name__=='__main__':print(json.dumps(demonstration(),indent=2,sort_keys=True))
