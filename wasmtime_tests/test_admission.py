"""Real pinned Wasmtime and the native Rust authority; no model/network mocks."""
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier, Event
import gc
import pickle
import struct
import unittest
from unittest.mock import patch

import wasmtime as w
from co2 import (
    Coherence, CurrentArtifactStatus, ContextValidity, DependencyAssurance,
    DependencyStrategy, DuplicateArtifactError, EvidenceAdmissionError, ExecutionKind, OutputSubmission,
    PlanAction, ResourceDependency, StaleDependencyError, UnknownArtifactError,
)
from co2.integrations.wasmtime import (
    ExecutionEvidence, PreparedExecution, VersionedInteger, WasmtimeAuthority,
    WasmtimeProfile, WasmtimeProvider,
)

SUM = '''(module(import "input" "read"(func $r(param i32)(result i64)))
 (func(export "run")(result i64)i32.const 0 call $r i32.const 1 call $r i64.const 2 i64.mul i64.add))'''
BRANCH = '''(module(import "input" "read"(func $r(param i32)(result i64)))
 (func(export "run")(result i64)i32.const 0 call $r i64.const 0 i64.gt_s
 if(result i64)i32.const 1 call $r else i32.const 2 call $r end))'''

def wasm(text): return bytes(w.wat2wasm(text))

class AdmissionTests(unittest.TestCase):
    def setUp(self):
        self.c = Coherence()
        self.values = {n: ('v1', v) for n,v in [('a',7),('b',4),('unread',90),('choice',1)]}
        for n in self.values: self.c.register_resource(n,'v1')
        self.admin = WasmtimeAuthority(self.c)
        self.p = self.admin.enroll('local', configuration_version='config1', profiles=tuple(WasmtimeProfile))

    def put(self,n,version,value):
        self.c.register_resource(n,version); self.values[n] = version,value

    def prepare(self, name='sum', names=('a','b','unread'), text=SUM, **kwargs):
        inputs = [VersionedInteger(n,*self.values[n]) for n in names]
        return self.p.prepare(name,wasm(text),resources=inputs,**kwargs)

    def publish(self, **kwargs):
        run = self.prepare(**kwargs); evidence = self.p.execute(run)
        return run, evidence, self.admin.admit(run,evidence)

    def absent(self,run):
        with self.assertRaises(UnknownArtifactError): self.c.record(run.artifact)

    def test_valid_execution_evidence_is_published_with_artifact_atomically(self):
        run,evidence,record=self.publish()
        self.assertEqual(evidence.output,struct.pack('<q',15))
        self.assertEqual(record.provenance.assurance,DependencyAssurance.SCOPED_RUNTIME_ENFORCED)
        self.assertEqual(len(record.invocation.dependencies),6)
        self.assertEqual(len(record.provenance.effective),5)
        metadata=record.provenance.evidence
        self.assertEqual(metadata.scope,'locally-trusted-broker-only-guest-v1')
        self.assertEqual(metadata.provider,'local')
        self.assertEqual(metadata.execution,run.execution)
        self.assertEqual([a.dependency.id for a in metadata.accesses],['a','b'])
        self.assertEqual(len(metadata.mandatory),3)
        self.assertEqual(self.c.record(run.artifact),record)

    def test_actual_planner_reuses_after_unread_update_and_recomputes_consumed(self):
        run,_,_=self.publish();self.put('unread','v2',91)
        self.assertEqual(self.c.plan().steps[0].action,PlanAction.REUSE)
        self.assertEqual(self.c.artifact_status(run.artifact),CurrentArtifactStatus(ContextValidity.VALID))
        self.put('a','v2',8)
        self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)

    def test_dynamic_branch_equal_output_replaces_provenance(self):
        self.put('b','v2',7)
        first,_,r1=self.publish(name='branch',names=('choice','a','b'),text=BRANCH)
        self.put('choice','v2',-1)
        self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)
        second,_,r2=self.publish(name='branch',names=('choice','a','b'),text=BRANCH)
        self.assertEqual(r1.artifact.value,r2.artifact.value)
        self.assertNotEqual(first.attempt,second.attempt)
        self.assertEqual([a.dependency.id for a in r1.provenance.evidence.accesses],['choice','a'])
        self.assertEqual([a.dependency.id for a in r2.provenance.evidence.accesses],['choice','b'])
        self.put('a','v2',123);self.assertEqual(self.c.plan().steps[0].action,PlanAction.REUSE)
        self.put('b','v3',123);self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)

    def test_ordinary_runtime_observation_keeps_full_fallback(self):
        self.c.begin('ordinary','ordinary',resources=('a','unread'),strategy=DependencyStrategy.RUNTIME_ENFORCED,execution=ExecutionKind.DETERMINISTIC)
        self.c.context('ordinary').resource('a')
        r=self.c.complete('ordinary','ordinary-art',b'anything')
        self.assertEqual(r.provenance.assurance,DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        self.assertIsNone(r.provenance.evidence)
        self.put('unread','v2',91);self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)

    def test_independent_native_executions_can_run_concurrently(self):
        runs=[self.prepare(name=f'parallel-{n}') for n in range(3)]
        with ThreadPoolExecutor(max_workers=3) as pool:
            evidence=list(pool.map(self.p.execute,runs))
        records=[self.admin.admit(r,e) for r,e in zip(runs,evidence)]
        self.assertEqual(len({r.provenance.evidence.execution for r in records}),3)
        self.assertTrue(all(r.artifact.value==struct.pack('<q',15) for r in records))

    def test_executable_example_uses_actual_plans_and_execution_counters(self):
        from examples.wasmtime_selective import demonstration
        result=demonstration()
        self.assertEqual(result['total_guest_executions'],10)
        self.assertEqual(result['published_artifacts'],7)
        self.assertEqual(result['rejected_stale_results'],3)
        self.assertEqual(result['scenarios']['unread_changed'],{'action':'reuse','actual_executions':1})
        self.assertEqual(result['scenarios']['previous_branch_input_changed']['action'],'reuse')

    def test_required_attempt_cannot_downgrade_via_complete_or_complete_outputs(self):
        run=self.prepare()
        for operation in (lambda:self.c.complete(run.attempt,'forged',b''),lambda:self.c.complete_outputs(run.attempt,[OutputSubmission('default','forged',b'')])):
            with self.assertRaisesRegex(EvidenceAdmissionError,'EvidenceRequired'):operation()
        with self.assertRaisesRegex(EvidenceAdmissionError,"EvidenceRequired"):self.c.context(run.attempt)
        self.absent(run)
        self.admin.admit(run,self.p.execute(run))

    def test_python_cannot_construct_finish_or_submit_manifests_as_evidence(self):
        run=self.prepare()
        for cls in (ExecutionEvidence,PreparedExecution):
            with self.assertRaises(TypeError):cls()
            with self.assertRaises(TypeError):object.__new__(cls)
        for fake in ({'observed':['a'],'verified':True,'assurance':'scoped_runtime_enforced'},b'signed',True,object()):
            with self.assertRaises(TypeError):self.admin.admit(run,fake)
        self.assertFalse(hasattr(self.p._native,'seal'))
        self.assertFalse(hasattr(self.c._native,'admit_local'))
        self.assertFalse(hasattr(self.c._native,'seal_local'))
        self.absent(run)

    def test_output_and_evidence_substitution_are_rejected(self):
        first=self.prepare();evidence=self.p.execute(first)
        second=self.prepare()
        with self.assertRaisesRegex(EvidenceAdmissionError,'InvalidEvidence'):self.admin.admit(second,evidence)
        with self.assertRaises(AttributeError):evidence.output=b'changed'
        with self.assertRaises((TypeError,pickle.PicklingError)):pickle.dumps(evidence)
        with self.assertRaises(TypeError):self.admin._native.admit(first,evidence,b'changed')
        self.absent(second)
        self.admin.admit(first,evidence)

    def test_cross_authority_reuse_rejected_even_with_same_identifiers(self):
        run=self.prepare(attempt='same',execution='same',artifact='same')
        evidence=self.p.execute(run)
        other=Coherence();admin=WasmtimeAuthority(other)
        with self.assertRaisesRegex(EvidenceAdmissionError,'InvalidEvidence'):admin.admit(run,evidence)
        self.assertEqual(other.plan().steps,())
        self.admin.admit(run,evidence)

    def test_unknown_revoked_and_reenrolled_providers(self):
        with self.assertRaisesRegex(EvidenceAdmissionError,'UnknownProvider'):self.admin.provider('missing')
        run=self.prepare();evidence=self.p.execute(run)
        self.admin.revoke('local')
        with self.assertRaisesRegex(EvidenceAdmissionError,'RevokedProvider'):self.admin.admit(run,evidence)
        self.absent(run)
        self.p=self.admin.enroll('local',configuration_version='config2')
        _,_,r=self.publish();self.assertGreater(r.provenance.evidence.enrollment_generation,1)

    def test_enrollment_generation_and_profile_changes_reject_pending_evidence(self):
        for change in ('config','profile'):
            self.setUp();run=self.prepare();evidence=self.p.execute(run)
            old=self.p
            self.p=self.admin.enroll('local',configuration_version='config2',profiles=(WasmtimeProfile.BROKER_I64_V2_TIGHT,))
            with self.assertRaisesRegex(EvidenceAdmissionError,'EnrollmentChanged'):self.admin.admit(run,evidence)
            self.absent(run)
            with self.assertRaisesRegex(EvidenceAdmissionError,'EnrollmentChanged'):old.prepare('new',wasm(SUM))
            with self.assertRaisesRegex(EvidenceAdmissionError,'UnsupportedProfile'):self.p.prepare('new',wasm(SUM))

    def test_unsupported_and_caller_asserted_profile_rejected(self):
        with self.assertRaises(TypeError):self.admin.enroll('other',configuration_version='v1',profiles=['made-up'])
        with self.assertRaisesRegex(EvidenceAdmissionError,'UnsupportedProfile'):self.admin._native.enroll(self.admin._installation,'other','v1',['made-up'])
        with self.assertRaises(TypeError):self.prepare(profile='made-up')

    def test_actual_workload_profile_mapping_and_provider_config_invalidation(self):
        for change in ('workload','profile','mapping','provider'):
            self.setUp();self.publish()
            if change=='provider':self.admin.enroll('local',configuration_version='config2')
            else:
                self.p.configure('sum',wasm(SUM.replace('i64.const 2','i64.const 3') if change=='workload' else SUM),
                    resources=('b','a','unread') if change=='mapping' else ('a','b','unread'),
                    profile=WasmtimeProfile.BROKER_I64_V2_TIGHT if change=='profile' else WasmtimeProfile.BROKER_I64_V2)
            self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)

    def test_provider_control_resources_cannot_be_overwritten(self):
        _,_,record=self.publish()
        for ref in record.provenance.evidence.mandatory:
            with self.assertRaisesRegex(EvidenceAdmissionError,'ReservedControl'):self.c.register_resource(ref.id,'forged')
        self.assertEqual(self.c.plan().steps[0].action,PlanAction.REUSE)

    def test_duplicate_admission_and_execution_are_fenced(self):
        run=self.prepare();evidence=self.p.execute(run);barrier=Barrier(2)
        def admit():
            barrier.wait()
            try:self.admin.admit(run,evidence);return True
            except EvidenceAdmissionError as exc:self.assertIn('Replay',str(exc));return False
        with ThreadPoolExecutor(max_workers=2) as pool:self.assertEqual(sorted(pool.map(lambda _:admit(),range(2))),[False,True])
        with self.assertRaisesRegex(EvidenceAdmissionError,'Replay'):self.p.execute(run)
        with self.assertRaisesRegex(EvidenceAdmissionError,'Replay'):self.prepare(execution=run.execution)

    def test_full_snapshot_admission_rejects_unread_and_consumed_updates_and_aba(self):
        for name in ('a','unread'):
            for aba in (False,True):
                self.setUp();run=self.prepare();evidence=self.p.execute(run)
                self.put(name,'v2',100)
                if aba:self.put(name,'v1',self.values[name][1])
                with self.assertRaises(StaleDependencyError):self.admin.admit(run,evidence)
                self.absent(run);self.assertEqual(self.c.plan().steps,())
                with self.assertRaisesRegex(EvidenceAdmissionError,'Replay'):self.admin.admit(run,evidence)
                with self.assertRaisesRegex(EvidenceAdmissionError,'AttemptFailed'):self.c.complete(run.attempt,'fallback',b'')

    def during_read(self,change):
        run=self.prepare();ready,resume=Event(),Event();define=w.Linker.define_func
        def instrument(linker,module,name,ty,func,access_caller=False):
            def wrapped(handle):
                value=func(handle)  # actual native broker records before this gate
                if handle==1:
                    ready.set()
                    if not resume.wait(5):raise RuntimeError('test rendezvous timeout')
                return value
            return define(linker,module,name,ty,wrapped,access_caller)
        with patch.object(w.Linker,'define_func',instrument),ThreadPoolExecutor(max_workers=1) as pool:
            work=pool.submit(self.p.execute,run)
            try:self.assertTrue(ready.wait(5));change()
            finally:resume.set()
            return run,work.result(timeout=5)

    def test_concurrent_resource_changes_and_aba_during_real_guest(self):
        for aba in (False,True):
            self.setUp()
            def change():
                self.put('a','v2',8)
                if aba:self.put('a','v1',7)
            run,evidence=self.during_read(change)
            self.assertEqual(evidence.output,struct.pack('<q',15))
            with self.assertRaises(StaleDependencyError):self.admin.admit(run,evidence)
            self.absent(run)

    def test_revocation_during_execution_rejects_without_publication(self):
        run,evidence=self.during_read(lambda:self.admin.revoke('local'))
        with self.assertRaisesRegex(EvidenceAdmissionError,'RevokedProvider'):self.admin.admit(run,evidence)
        self.absent(run)

    def test_atomic_artifact_identity_failure_publishes_no_evidence_or_edges(self):
        self.c.begin('original','original',execution=ExecutionKind.DETERMINISTIC)
        original=self.c.complete('original','occupied',b'original')
        run=self.prepare(artifact='occupied');evidence=self.p.execute(run)
        with self.assertRaises(DuplicateArtifactError) as exc:self.admin.admit(run,evidence)
        self.assertIn('DuplicateArtifact',str(exc.exception))
        self.assertEqual(self.c.record('occupied'),original)
        self.assertEqual(len(self.c.plan().steps),1)
        with self.assertRaisesRegex(EvidenceAdmissionError,'Replay'):self.admin.admit(run,evidence)

    def test_initialization_reads_are_captured_even_if_values_discarded(self):
        text='''(module(import "input" "read"(func $r(param i32)(result i64)))
          (func $s i32.const 2 call $r drop)(start $s)
          (func(export "run")(result i64)i32.const 0 call $r))'''
        _,_,r=self.publish(text=text)
        self.assertEqual([(a.phase,a.dependency.id) for a in r.provenance.evidence.accesses],[('initialization','unread'),('run','a')])
        self.put('unread','v2',91);self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)

    def test_profile_limits_ambient_access_and_failure_do_not_publish(self):
        texts=[
          '(module(import "host" "exec"(func))(func(export "run")(result i64)i64.const 0))',
          '(module(import "wasi_snapshot_preview1" "environ_get"(func))(func(export "run")(result i64)i64.const 0))',
          '(module(memory 0 0)(func(export "run")(result i64)i64.const 0))',
          '(module(table 1 funcref)(func(export "run")(result i64)i64.const 0))',
          '(module(func(export "run")(result i64)(loop $l br $l)i64.const 0))',
          '(module(func $r(result i64)call $r)(export "run"(func $r)))',
          '(module(func(export "run")(result i64)unreachable))',
          '(module(func(export "run")(result i64)i64.const 0)(func(export "manifest")))',
          SUM.replace('i32.const 0','i32.const -1'),SUM.replace('i32.const 0','i32.const 3'),
        ]
        for text in texts:
            with self.subTest(text=text):
                run=self.prepare(text=text)
                with self.assertRaises(Exception):self.p.execute(run)
                self.absent(run)
                with self.assertRaisesRegex(EvidenceAdmissionError,'AttemptFailed'):self.c.complete(run.attempt,'forged',b'')
        self.publish()  # fresh attempt succeeds after the failures

    def test_upstream_artifacts_use_broker_and_equal_replacement_invalidates(self):
        producer,_,r=self.publish()
        run=self.p.prepare('child',wasm(SUM),resources=[VersionedInteger('a','v1',7)],artifacts=(producer.artifact,))
        evidence=self.p.execute(run);record=self.admin.admit(run,evidence)
        self.assertEqual(record.artifact.value,struct.pack('<q',37))
        self.publish()
        child=next(s for s in self.c.plan().steps if s.computation=='child')
        self.assertEqual(child.action,PlanAction.RECOMPUTE)

    def test_unread_upstream_replacement_before_publication_rejects_admission(self):
        producer,_,_=self.publish()
        run=self.p.prepare('pending-child',wasm(SUM),
            resources=[VersionedInteger(n,*self.values[n]) for n in ('a','b','unread')],
            artifacts=(producer.artifact,))
        evidence=self.p.execute(run)
        self.publish()  # equal bytes, different upstream identity; even unread grants are checked
        with self.assertRaises(StaleDependencyError):self.admin.admit(run,evidence)
        self.absent(run)

    def test_execution_classification_cannot_be_changed_by_native_provider(self):
        from co2 import ExecutionClassificationMismatchError
        self.c.begin('funded','funding',execution=ExecutionKind.IRREVERSIBLE_OPERATION)
        self.c.complete('funded','funded-art',struct.pack('<q',1))
        with self.assertRaises(ExecutionClassificationMismatchError):self.prepare(name='funding')
        self.assertEqual(self.c.record('funded-art').invocation.execution,ExecutionKind.IRREVERSIBLE_OPERATION)

    def test_source_version_skew_is_rejected_and_unreported_changes_remain_trusted(self):
        with self.assertRaises(StaleDependencyError):self.p.prepare('skew',wasm(SUM),resources=[VersionedInteger('a','wrong',7)])
        run,_,_=self.publish()
        external_value=900  # not reported; does not change known authority versions
        self.assertNotEqual(external_value,self.values['a'][1])
        self.assertEqual(self.c.plan().steps[0].action,PlanAction.REUSE)

    def test_handles_retain_authority_lifetime_and_instances_are_independent(self):
        run=self.prepare();evidence=self.p.execute(run);del self.c;gc.collect()
        record=self.admin.admit(run,evidence)
        self.assertEqual(record.artifact.id,run.artifact)
        self.assertEqual(Coherence().plan().steps,())

if __name__=='__main__':unittest.main()
