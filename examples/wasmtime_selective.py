"""Actual scoped admission and Co2 plans. Host explicitly owns every execution."""
from __future__ import annotations
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import json
import platform
from threading import Event, RLock
import wasmtime as w

from co2 import Coherence, DependencyAssurance, PlanAction, StaleDependencyError, UnknownArtifactError
from co2.integrations.wasmtime import VersionedInteger, WasmtimeAuthority, WasmtimeProfile

SUM = '''(module(import "input" "read"(func $r(param i32)(result i64)))
 (func(export "run")(result i64)i32.const 0 call $r i32.const 1 call $r i64.const 2 i64.mul i64.add))'''
BRANCH = '''(module(import "input" "read"(func $r(param i32)(result i64)))
 (func(export "run")(result i64)i32.const 0 call $r i64.const 0 i64.gt_s
 if(result i64)i32.const 1 call $r else i32.const 2 call $r end))'''

class Host:
    def __init__(self,counters):
        self.core=Coherence();self.admin=WasmtimeAuthority(self.core)
        self.provider=self.admin.enroll('local-reference',configuration_version='v1',profiles=tuple(WasmtimeProfile))
        self.sources={};self.lock=RLock();self.counters=counters;self.published=[]
        for n,v in [('a',7),('b',4),('unread',90),('choice',1)]:self.put(n,'v1',v)
    def put(self,n,version,value):
        with self.lock:
            self.core.register_resource(n,version);self.sources[n]=(version,value)
    def prepare(self,name,names=('a','b','unread'),text=SUM):
        with self.lock:
            return self.provider.prepare(name,bytes(w.wat2wasm(text)),resources=[VersionedInteger(n,*self.sources[n]) for n in names])
    def execute(self,name,run):
        self.counters[name]+=1
        return self.provider.execute(run)
    def run(self,name,names=('a','b','unread'),text=SUM):
        run=self.prepare(name,names,text);evidence=self.execute(name,run)
        record=self.admin.admit(run,evidence);self.published.append(record)
        assert record.provenance.assurance is DependencyAssurance.SCOPED_RUNTIME_ENFORCED
        return record
    def step(self,name):return next(s for s in self.core.plan().steps if s.computation==name)


def demonstration():
    counts=Counter();h=Host(counts);hosts=[h];scenarios={}
    first=h.run('sum')
    scenarios['initial']={'output':int.from_bytes(first.artifact.value,'little',signed=True),
        'captured_dependencies':len(first.invocation.dependencies),'effective_dependencies':len(first.provenance.effective),
        'granted':['a','b','unread'],'consumed':[a.dependency.id for a in first.provenance.evidence.accesses],
        'assurance':first.provenance.assurance.value}
    h.put('unread','v2',91);assert h.step('sum').action is PlanAction.REUSE
    scenarios['unread_changed']={'action':h.step('sum').action.value,'actual_executions':counts['sum']}
    h.put('a','v2',8);assert h.step('sum').action is PlanAction.RECOMPUTE
    scenarios['consumed_changed']={'action':h.step('sum').action.value}
    second=h.run('sum');assert first.artifact.attempt!=second.artifact.attempt
    scenarios['replacement']={'actual_executions':counts['sum'],'new_attempt':True,'new_artifact':first.artifact.id!=second.artifact.id}
    branch1=h.run('branch',('choice','a','b'),BRANCH)
    h.put('choice','v2',-1);assert h.step('branch').action is PlanAction.RECOMPUTE
    scenarios['condition_changed']={'action':h.step('branch').action.value}
    branch2=h.run('branch',('choice','a','b'),BRANCH)
    h.put('a','v3',9);assert h.step('branch').action is PlanAction.REUSE
    scenarios['previous_branch_input_changed']={'action':h.step('branch').action.value,'actual_executions':counts['branch'],
        'consumed_before':[a.dependency.id for a in branch1.provenance.evidence.accesses],
        'consumed_after':[a.dependency.id for a in branch2.provenance.evidence.accesses]}
    for change in ('workload','profile','provider'):
        x=Host(counts);hosts.append(x);name=f'control-{change}';x.run(name)
        if change=='provider':x.admin.enroll('local-reference',configuration_version='v2')
        else:x.provider.configure(name,bytes(w.wat2wasm(SUM.replace('i64.const 2','i64.const 3') if change=='workload' else SUM)),
            resources=('a','b','unread'),profile=WasmtimeProfile.BROKER_I64_V2_TIGHT if change=='profile' else WasmtimeProfile.BROKER_I64_V2)
        assert x.step(name).action is PlanAction.RECOMPUTE
        scenarios[f'{change}_changed']={'action':x.step(name).action.value,
            'causes':len(x.step(name).causes)}
    rejected=0
    for changed in ('consumed','unread','aba'):
        x=Host(counts);hosts.append(x);name=f'late-{changed}';run=x.prepare(name)
        ready,resume=Event(),Event()
        def work():
            evidence=x.execute(name,run);ready.set()
            if not resume.wait(5):raise RuntimeError('host publication rendezvous timeout')
            return x.admin.admit(run,evidence)
        with ThreadPoolExecutor(max_workers=1) as pool:
            pending=pool.submit(work)
            try:
                assert ready.wait(5)
                source='unread' if changed=='unread' else 'a';x.put(source,'v2',99)
                if changed=='aba':x.put(source,'v1',7)
            finally:resume.set()
            try:pending.result(timeout=5)
            except StaleDependencyError:rejected+=1
            else:raise AssertionError('stale admission accepted')
        try:x.core.record(run.artifact)
        except UnknownArtifactError:pass
        else:raise AssertionError('partial artifact published')
        scenarios[name]={'admission_rejected':True,'artifact_published':False,
            'update_boundary':'concurrent host thread, after guest completion and before publication'}
    return {'phase':'5F.2B','recorded_utc':datetime.now(timezone.utc).isoformat(),
        'platform':platform.system()+'/'+platform.machine(),'python':platform.python_version(),
        'actual_guest_executions':dict(sorted(counts.items())),'total_guest_executions':sum(counts.values()),
        'published_artifacts':sum(len(x.published) for x in hosts),'rejected_stale_results':rejected,
        'all_dispositions_from_co2':True,'scenarios':scenarios}

if __name__=='__main__':print(json.dumps(demonstration(),indent=2,sort_keys=True))
