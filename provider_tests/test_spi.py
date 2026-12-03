"""Both providers execute actual bounded workloads; no evidence-manifest doubles."""
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
import struct
import unittest
from co2 import Coherence,PlanAction,DependencyStrategy,ExecutionKind,DependencyAssurance,EvidenceAdmissionError,StaleDependencyError,UnknownArtifactError
from co2.runtime import ProviderAuthority,ResourceSnapshot,ProviderInstallation,PreparedExecution,ExecutionEvidence,SPI_VERSION
from co2.integrations.bounded_expression import expression_installation,PROFILE
from co2.integrations.wasmtime import wasmtime_installation

PROGRAM=b'(add (read 0) (mul (const 2) (read 1)))'
BRANCH=b'(if-positive (read 0) (read 1) (read 2))'
class ProviderTests(unittest.TestCase):
 def setUp(self):
  self.c=Coherence();self.a=ProviderAuthority(self.c);self.i=expression_installation()
  self.p=self.a.enroll(self.i,'expr',configuration_version='v1',profiles=[PROFILE])
  self.values={n:('v1',v) for n,v in [('a',b'000000000000000000000007'),('b',b'4'),('c',b'90'),('cond',b'1')]}
  for n in self.values:self.c.register_resource(n,'v1')
 def prepare(self,name='sum',program=PROGRAM,names=('a','b','c'),**kwargs):
  return self.p.prepare(name,program,profile=PROFILE,resources=[ResourceSnapshot(n,*self.values[n]) for n in names],**kwargs)
 def publish(self,**kwargs):
  r=self.prepare(**kwargs);e=self.p.execute(r);return r,e,self.a.admit(r,e)
 def put(self,n,v,value):self.c.register_resource(n,v);self.values[n]=(v,value)
 def test_versioned_real_provider_and_variable_bytes(self):
  r,e,record=self.publish();self.assertEqual(SPI_VERSION,(1,0));self.assertEqual(e.output,b'15')
  self.assertEqual(record.provenance.assurance,DependencyAssurance.SCOPED_RUNTIME_ENFORCED)
  self.assertEqual([a.phase for a in record.provenance.evidence.accesses],['evaluate','evaluate'])
 def test_postpublication_reuse_and_full_snapshot_before_publication(self):
  r,e,record=self.publish();self.put('c','v2',b'91');self.assertEqual(self.c.plan().steps[0].action,PlanAction.REUSE)
  pending=self.prepare(name='late');out=self.p.execute(pending);self.put('c','v3',b'92')
  with self.assertRaises(StaleDependencyError):self.a.admit(pending,out)
  with self.assertRaises(UnknownArtifactError):self.c.record(pending.artifact)
 def test_consumed_update_and_branch_replacement(self):
  self.put('b','v2',b'7');first,e,r1=self.publish(name='branch',program=BRANCH,names=('cond','a','b'))
  self.put('cond','v2',b'-1');self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)
  second,e,r2=self.publish(name='branch',program=BRANCH,names=('cond','a','b'));self.assertEqual(r1.artifact.value,r2.artifact.value)
  self.put('a','v2',b'9');self.assertEqual(self.c.plan().steps[0].action,PlanAction.REUSE)
  self.put('b','v3',b'9');self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)
 def test_switching_enrollment_for_same_implementation_invalidates_workload(self):
  self.publish();other=self.a.enroll(expression_installation(),'other',configuration_version='v1',profiles=[PROFILE])
  other.configure('sum',PROGRAM,profile=PROFILE,resources=('a','b','c'))
  self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)
 def test_unknown_profile_and_provider(self):
  with self.assertRaisesRegex(EvidenceAdmissionError,'UnsupportedProfile'):self.a.enroll(self.i,'bad',configuration_version='v1',profiles=['fabricated'])
  with self.assertRaisesRegex(EvidenceAdmissionError,'UnknownProvider'):self.a.provider('missing')
 def test_native_installation_and_evidence_cannot_be_fabricated(self):
  for cls in (ProviderInstallation,PreparedExecution,ExecutionEvidence):
   with self.assertRaises(TypeError):cls()
  for fake in ({'complete':True},lambda:True,b'signed receipt'):
   with self.assertRaises(TypeError):self.a.enroll(fake,'fake',configuration_version='v1',profiles=[PROFILE])
  r=self.prepare()
  with self.assertRaises(TypeError):self.a.admit(r,{'verified':True})
 def test_cross_provider_run_and_evidence_rejected(self):
  other=self.a.enroll(expression_installation(),'independent-enrollment',configuration_version='v1',profiles=[PROFILE])
  r=self.prepare();e=self.p.execute(r)
  with self.assertRaisesRegex(EvidenceAdmissionError,'InvalidEvidence'):other.execute(r)
  different=other.prepare('other',PROGRAM,profile=PROFILE,resources=[ResourceSnapshot(n,*self.values[n]) for n in ('a','b','c')])
  with self.assertRaisesRegex(EvidenceAdmissionError,'InvalidEvidence'):self.a.admit(different,e)
  self.a.admit(r,e)
 def test_cross_implementation_evidence_substitution(self):
  import wasmtime
  wasm=self.a.enroll(wasmtime_installation(),'wasm',configuration_version='v1',profiles=['co2-local-broker-i64/2'])
  module=bytes(wasmtime.wat2wasm('(module(func(export "run")(result i64)i64.const 15))'))
  w=wasm.prepare('wasm-constant',module,profile='co2-local-broker-i64/2');we=wasm.execute(w)
  r=self.prepare();e=self.p.execute(r)
  for run,proof in [(r,we),(w,e)]:
   with self.assertRaisesRegex(EvidenceAdmissionError,'InvalidEvidence'):self.a.admit(run,proof)
  self.a.admit(w,we);self.a.admit(r,e)
 def test_cross_authority_and_attempt_rejection(self):
  r=self.prepare();e=self.p.execute(r);other=ProviderAuthority(Coherence())
  with self.assertRaisesRegex(EvidenceAdmissionError,'InvalidEvidence'):other.admit(r,e)
  second=self.prepare()
  with self.assertRaisesRegex(EvidenceAdmissionError,'InvalidEvidence'):self.a.admit(second,e)
  self.a.admit(r,e)
 def test_concurrent_admission_and_replay(self):
  r=self.prepare();e=self.p.execute(r);barrier=Barrier(2)
  def work():
   barrier.wait()
   try:self.a.admit(r,e);return True
   except EvidenceAdmissionError:return False
  with ThreadPoolExecutor(max_workers=2) as pool:self.assertEqual(sorted(pool.map(lambda _:work(),range(2))),[False,True])
  with self.assertRaisesRegex(EvidenceAdmissionError,'Replay'):self.p.execute(r)
 def test_revocation_and_provider_control_invalidation(self):
  r,e,record=self.publish();pending=self.prepare(name='late');out=self.p.execute(pending)
  self.a.revoke('expr');self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)
  with self.assertRaisesRegex(EvidenceAdmissionError,'RevokedProvider'):self.a.admit(pending,out)
 def test_workload_profile_configuration_mandatory_and_protected(self):
  r,e,record=self.publish()
  for control in record.provenance.evidence.mandatory:
   with self.assertRaisesRegex(EvidenceAdmissionError,'ReservedControl'):self.c.register_resource(control.id,'fake')
  self.p.configure('sum',b'(read 0)',profile=PROFILE,resources=('a','b','c'))
  self.assertEqual(self.c.plan().steps[0].action,PlanAction.RECOMPUTE)
  self.a.enroll(self.i,'expr',configuration_version='v2',profiles=[PROFILE])
  with self.assertRaisesRegex(EvidenceAdmissionError,'EnrollmentChanged'):self.prepare()
 def test_ordinary_registration_remains_fallback_and_required_cannot_downgrade(self):
  self.c.begin('ordinary','ordinary',resources=['a','c'],strategy=DependencyStrategy.RUNTIME_ENFORCED,execution=ExecutionKind.DETERMINISTIC)
  record=self.c.complete('ordinary','ordinary-art',b'output');self.assertEqual(record.provenance.assurance,DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
  r=self.prepare()
  with self.assertRaisesRegex(EvidenceAdmissionError,'EvidenceRequired'):self.c.complete(r.attempt,'fake',b'')
 def test_aba_and_artifact_replacement_reject_pending(self):
  r=self.prepare();e=self.p.execute(r);self.put('c','v2',b'99');self.put('c','v1',b'90')
  with self.assertRaises(StaleDependencyError):self.a.admit(r,e)
 def test_ambient_operations_bounds_and_malformed_inputs_do_not_publish(self):
  for code in (b'(env HOME)',b'(open /tmp/data)',b'(network x)',b'(read -1)',b'(read 0) (const 5)',b'(add (const 9223372036854775807) (const 1))',b'(read 99)'):
   with self.subTest(code=code):
    try:r=self.prepare(program=code)
    except ValueError:continue
    with self.assertRaises((ValueError,EvidenceAdmissionError)):self.p.execute(r)
    with self.assertRaises(UnknownArtifactError):self.c.record(r.artifact)
  self.put('a','v2',b'not-an-integer');r=self.prepare()
  with self.assertRaises(ValueError):self.p.execute(r)
  with self.assertRaises(UnknownArtifactError):self.c.record(r.artifact)
 def test_executable_substitution_demonstration(self):
  from examples.provider_substitution import demonstration
  r=demonstration();self.assertEqual(r['total_executions'],8);self.assertEqual(r['published_artifacts'],8)
  for p in r['providers'].values():self.assertEqual(p['unread_action'],'reuse');self.assertEqual(p['previous_branch_action'],'reuse')
if __name__=='__main__':unittest.main()
