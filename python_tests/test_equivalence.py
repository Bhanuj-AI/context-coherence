"""Python-facing equivalence contracts; native algorithms use accepted qualification."""
from __future__ import annotations
import copy
from concurrent.futures import ThreadPoolExecutor
from dataclasses import FrozenInstanceError
import gc
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import unittest
from unittest.mock import patch
import co2 as c

D=c.ExecutionKind.DETERMINISTIC
E=c.DependencySemantics.EXACT_BYTES
S=c.DependencySemantics.ARTIFACT_VERSION

class EquivalenceTests(unittest.TestCase):
    def memory(self) -> c.Coherence:
        return c.Coherence.with_dependency_equivalence(c.LifecycleConfig(retention=c.RetentionPolicy()))
    def source(self, core:c.Coherence, n:int, value:bytes=b'same') -> None:
        core.begin(f'a{n}','A',resources=['data'],execution=D)
        core.complete(f'a{n}',f'A{n}',value)
    def consumer(self, core:c.Coherence, name:str='B', artifact:str='B1', input:str='A1', mode:c.DependencySemantics=E) -> None:
        core.begin_contracted(name+'-attempt',name,resources=['code'],artifacts=[input],contracts=[c.TrustedOutputContract(artifact_inputs=((input,mode),),mandatory_controls=('code',))], execution=D)
        core.complete(name+'-attempt',artifact,b'computed')
    def setup(self, core:c.Coherence) -> None:
        core.register_resource('data','1');core.register_mandatory_resource('code','1');self.source(core,1);self.consumer(core)
    def test_strict_defaults_and_optin_disabled_errors(self) -> None:
        core=c.Coherence()
        with self.assertRaises(c.EquivalenceDisabledError):core.equivalence_statistics()
        core.begin('a','A',execution=D);core.complete('a','A1',b'same')
        core.begin('b','B',artifacts=['A1'],execution=D);core.complete('b','B1',b'x')
        core.begin('a2','A',execution=D);core.complete('a2','A2',b'same')
        self.assertIs(core.plan().steps[1].action,c.PlanAction.RECOMPUTE)
    def test_current_support_original_history_and_direct_reconciliation(self) -> None:
        core=self.memory();self.setup(core);record=core.record('B1');old=core.current_validity('B1');self.source(core,2)
        assessment=core.assess_reuse('B1');self.assertIs(assessment.eligibility.kind,c.ReuseEligibilityKind.RECONCILIATION_ELIGIBLE)
        self.assertIs(assessment.context_validity,c.ContextValidity.STALE)
        outcome=core.reconcile_reuse('B1');self.assertIs(outcome.kind,c.ReconciliationKind.RECONCILED);assert outcome.witness is not None
        now=core.current_validity('B1');self.assertEqual(now.coordinates,c.OutputCoordinates(1,1,2,1));self.assertFalse(now.original_snapshot_current)
        self.assertIs(now.status.validity,c.ContextValidity.VALID)  # type: ignore[union-attr]
        self.assertEqual(core.record('B1'),record);self.assertEqual(now.captured_artifact_bindings,old.captured_artifact_bindings)
        self.assertEqual(now.basis,c.ValidityBasis(c.ValidityBasisKind.VALUE_CONTINUITY,2));self.assertEqual(core.continuity_witness('B1',2),outcome.witness)
        self.assertIs(core.reconcile_reuse('B1').kind,c.ReconciliationKind.UNCHANGED)
        self.assertIs(old.basis.kind,c.ValidityBasisKind.ORIGINAL_PUBLICATION)
    def test_nested_snapshots_and_input_contracts_are_immutable(self) -> None:
        inputs=[('A1',E)];controls=['code'];contract=c.TrustedOutputContract(artifact_inputs=inputs,mandatory_controls=controls)  # type: ignore[arg-type]
        inputs.clear();controls.clear();self.assertEqual(contract.artifact_inputs,(('A1',E),))
        core=self.memory();self.setup(core);v=core.current_validity('B1')
        with self.assertRaises(FrozenInstanceError):v.coordinates.value_revision=7  # type: ignore[misc]
        with self.assertRaises(FrozenInstanceError):v.contract.output='changed'  # type: ignore[union-attr,misc]
        core.close();self.assertEqual(v.captured_artifact_bindings[0].artifact,'A1')
    def test_python_conversion_failure_does_not_rollback_native_reconciliation(self) -> None:
        core=self.memory();self.setup(core);self.source(core,2);original=core.record('B1')
        with patch('co2._api._witness',side_effect=RuntimeError('injected Python snapshot conversion')):
            with self.assertRaisesRegex(RuntimeError,'snapshot conversion'):core.reconcile_reuse('B1')
        self.assertEqual(core.current_validity('B1').coordinates.continuity_epoch,2)
        self.assertEqual(core.equivalence_statistics().retained_witnesses,1)
        self.assertEqual(core.record('B1'),original)
        self.assertIs(core.reconcile_reuse('B1').kind,c.ReconciliationKind.UNCHANGED)

    def test_value_change_aba_and_typed_rejection(self) -> None:
        core=self.memory();self.setup(core);self.source(core,2,b'different');self.source(core,3,b'same')
        with self.assertRaises(c.ReuseIneligibleError) as ctx:core.reconcile_reuse('B1')
        self.assertIs(ctx.exception.reason,c.ReuseRejection.VALUE_CHANGED);self.assertIsInstance(ctx.exception,c.EquivalenceError)
        self.assertEqual(core.equivalence_statistics().retained_witnesses,0)
    def test_mixed_semantics_and_continuity_explanations(self) -> None:
        core=self.memory();self.setup(core);self.consumer(core,'strict', 'strict1',mode=S)
        core.begin('down','downstream',artifacts=['B1'],execution=D);core.complete('down','down1',b'x')
        self.source(core,2);core.reconcile_reuse('B1')
        self.assertIs(core.assess_reuse('strict1').eligibility.reason,c.ReuseRejection.STRICT_DEPENDENCY_CHANGED)
        step=core.explain_artifact('down1');reason=next(x.reason for x in step.causes if isinstance(x.reason,c.ContextContinuityChanged))
        self.assertEqual(reason,c.ContextContinuityChanged('B1',1,2))
        core.begin('scoped','scope',artifacts=['B1'],execution=D);self.assertEqual(core.context('scoped').artifact('B1').value,b'computed')
    def test_full_capture_late_result_and_contract_errors(self) -> None:
        core=self.memory();self.setup(core);core.register_resource('unused','1')
        contract=c.TrustedOutputContract(artifact_inputs=(('A1',E),),mandatory_controls=('code',))
        core.begin_contracted('late','late',resources=['code','unused'],artifacts=['A1'],strategy=c.DependencyStrategy.EXPLICIT_STRUCTURED,contracts=[contract], execution=D)
        core.register_resource('unused','2')
        with self.assertRaises(c.StaleDependencyError):core.complete('late','late-out',b'x')
        with self.assertRaises(c.UnknownArtifactError):core.record('late-out')
        with self.assertRaises(c.InvalidContractError):core.begin_contracted('bad','bad',resources=['code'],artifacts=['A1'],contracts=[c.TrustedOutputContract(artifact_inputs=(('unknown',E),),mandatory_controls=('code',))], execution=D)
        with self.assertRaises(c.InvalidContractError):core.begin_contracted('human','human',resources=['code'],contracts=[contract],execution=c.ExecutionKind.HUMAN_DECISION)
        with self.assertRaises(c.UnknownResourceError):core.begin_contracted('resource','resource',resources=['unknown'],contracts=[], execution=D)
    def test_multioutput_contracts_and_duplicate_results(self) -> None:
        core=self.memory();self.setup(core)
        core.begin_contracted('multi','multi',resources=['code'],artifacts=['A1'],contracts=[c.TrustedOutputContract(n,(('A1',mode),),('code',)) for n,mode in [('exact',E),('strict',S)]], execution=D)
        core.complete_outputs('multi',[c.OutputSubmission(n,n,b'\x00\xff') for n in ['exact','strict']]);self.source(core,2);core.reconcile_reuse('exact')
        self.assertIs(core.current_validity('exact').status.validity,c.ContextValidity.VALID)  # type: ignore[union-attr]
        self.assertIs(core.assess_reuse('strict').eligibility.kind,c.ReuseEligibilityKind.INELIGIBLE)
        with self.assertRaises(c.DuplicateAttemptError):core.complete('multi','another',b'x')
    def test_capacity_collection_pending_support_and_witness_history(self) -> None:
        core=self.memory();self.setup(core);self.source(core,2);w=core.reconcile_reuse('B1').witness
        core.begin('pending','pending',artifacts=['B1'],execution=D)
        self.source(core,3);core.reconcile_reuse('B1')
        with self.assertRaises(c.CapacityExceededError):core.collect_with_witness_budget(1)
        core.collect();self.assertEqual(core.continuity_witness('B1',2),w)
        core.abandon('pending');core.collect_with_witness_budget(1);self.assertIsNone(core.continuity_witness('B1',2));assert w is not None
        self.assertEqual(w.epoch,2);self.assertEqual(core.equivalence_statistics().retained_witnesses,1)
    def test_limits_input_validation_and_exact_unsigned_transport(self) -> None:
        with self.assertRaises(c.UnsupportedEquivalenceLifecycleError):c.Coherence.with_dependency_equivalence(limits=c.EquivalenceLimits(0,1))
        with self.assertRaises(TypeError):c.Coherence.with_dependency_equivalence(limits=c.EquivalenceLimits(True,1))
        core=c.Coherence.with_dependency_equivalence(limits=c.EquivalenceLimits((1<<64)-1,(1<<64)-1))
        self.assertIsNone(core.continuity_witness('absent',(1<<64)-1))
        with self.assertRaises(OverflowError):core.continuity_witness('absent',1<<64)
        with self.assertRaises(TypeError):core.collect_with_witness_budget(True)
        with self.assertRaises(TypeError):c.TrustedOutputContract(artifact_inputs=(('x','exact_bytes'),))  # type: ignore[arg-type]
    def test_shared_threads_and_independent_authority_ownership(self) -> None:
        core=self.memory();self.setup(core);self.source(core,2)
        with ThreadPoolExecutor(max_workers=4) as pool:outcomes=list(pool.map(lambda _:core.reconcile_reuse('B1').kind,range(8)))
        self.assertEqual(outcomes.count(c.ReconciliationKind.RECONCILED),1);self.assertEqual(core.equivalence_statistics().retained_witnesses,1)
        alias=copy.copy(core);core.close()
        with self.assertRaises(c.AuthorityClosedError):alias.assess_reuse('B1')
        other=self.memory();self.assertEqual(other.equivalence_statistics().retained_records,0)
    def test_concurrent_mandatory_update_never_mints_stale_validity(self) -> None:
        core=self.memory();self.setup(core);self.source(core,2);barrier=threading.Barrier(2)
        def update()->None:barrier.wait();core.register_resource('code','2')
        def reconcile()->None:
            barrier.wait()
            try:core.reconcile_reuse('B1')
            except c.ReuseIneligibleError:pass
        with ThreadPoolExecutor(max_workers=2) as pool:list(pool.map(lambda fn:fn(),[update,reconcile]))
        self.assertIs(core.current_validity('B1').status.validity,c.ContextValidity.STALE)  # type: ignore[union-attr]
        self.assertIsNotNone(core.assess_reuse('B1').eligibility.reason)
    def test_execution_restrictions_and_runtime_fallback(self)->None:
        core=self.memory();self.setup(core)
        for name,kind in [('human',c.ExecutionKind.HUMAN_DECISION),('funding',c.ExecutionKind.IRREVERSIBLE_OPERATION),('effect',c.ExecutionKind.SIDE_EFFECTING_OPERATION),('unknown',c.ExecutionKind.UNKNOWN)]:
            core.begin(name,name,artifacts=['B1'],execution=kind);core.complete(name,name,b'x')
        core.begin('runtime','runtime',artifacts=['A1'],strategy=c.DependencyStrategy.RUNTIME_ENFORCED,execution=D);core.context('runtime').artifact('A1');r=core.complete('runtime','runtime',b'x')
        self.assertIs(r.provenance.assurance,c.DependencyAssurance.RUNTIME_OBSERVED_FALLBACK)
        self.source(core,2);core.reconcile_reuse('B1');steps={s.computation:s.action for s in core.plan_actions().steps}
        self.assertIs(steps['human'],c.PlanAction.REVALIDATE);self.assertIs(steps['funding'],c.PlanAction.ESCALATE);self.assertIs(steps['effect'],c.PlanAction.BLOCK);self.assertIs(steps['unknown'],c.PlanAction.BLOCK)
        for name in ['human','funding','effect','unknown']:
            with self.assertRaises(c.ReuseIneligibleError):core.reconcile_reuse(name)

@unittest.skipUnless(c.persistence_available(),'optional native persistence build')
class DurableEquivalenceTests(EquivalenceTests):
    # Inherited tests intentionally exercise the same assertions through SQLite.
    def setUp(self)->None:
        self.temp=tempfile.TemporaryDirectory();self.instances:list[c.Coherence]=[];self.count=0
    def tearDown(self)->None:
        for core in self.instances:core.close()
        self.temp.cleanup()
    def memory(self)->c.Coherence:
        self.count+=1;core=c.Coherence.create_durable_with_dependency_equivalence(Path(self.temp.name)/f'state-{self.count}.db',c.LifecycleConfig(retention=c.RetentionPolicy()));self.instances.append(core);return core
    def test_strict_defaults_and_optin_disabled_errors(self)->None:
        # Strict durable mode remains distinct from the opt-in store codec.
        path=Path(self.temp.name)/'strict.db';core=c.Coherence.create_durable(path);core.close()
        with self.assertRaises(c.UnsupportedStorageError):c.Coherence.open_durable_with_dependency_equivalence(path)
    def test_recovery_readiness_original_support_and_old_boot_fences(self)->None:
        core=self.memory();self.setup(core);self.source(core,2);w=core.reconcile_reuse('B1').witness;original=core.record('B1')
        core.begin_contracted('late','late',resources=['code'],artifacts=['B1'],contracts=[c.TrustedOutputContract(artifact_inputs=(('B1',E),),mandatory_controls=('code',))], execution=D);identity=core.new_identity(c.IdentityKind.ATTEMPT)
        path=Path(self.temp.name)/'state-1.db';core.close()
        with self.assertRaises(c.UnsupportedStorageError):c.Coherence.open_durable(path)
        core=c.Coherence.open_durable_with_dependency_equivalence(path);self.instances.append(core)
        with self.assertRaises(c.RecoveryRequiredError):core.assess_reuse('B1')
        with self.assertRaises(c.InvalidReconciliationError):core.acknowledge_durable_equivalence_recovery()
        self.assertEqual(core.historical_artifact('B1').record,original)
        for name in core.authority_status().pending_sources:core.reconcile_source(name,'1')
        core.acknowledge_durable_equivalence_recovery();self.assertEqual(core.continuity_witness('B1',2),w);self.assertEqual(core.record('B1'),original)
        with self.assertRaises(c.InvalidIdentityError):core.discard_identity(c.IdentityKind.ATTEMPT,identity)
        with self.assertRaises(c.AbandonedAttemptError):core.complete('late','late-output',b'x')
        self.assertEqual(core.equivalence_statistics().retained_witnesses,1)
    def test_source_free_ack_is_explicit_on_every_boot(self)->None:
        core=self.memory();core.begin('constant','constant',execution=D);core.complete('constant','constant',b'x');core.close();path=Path(self.temp.name)/'state-1.db'
        for _ in range(2):
            core=c.Coherence.open_durable_with_dependency_equivalence(path);self.instances.append(core);self.assertIs(core.authority_status().readiness,c.AuthorityReadiness.RECOVERY_REQUIRED)
            with self.assertRaises(c.RecoveryRequiredError):core.plan_actions()
            core.acknowledge_durable_equivalence_recovery();self.assertIs(core.assess_reuse('constant').eligibility.kind,c.ReuseEligibilityKind.ALREADY_REUSABLE);core.close()



class EquivalenceProviderTests(unittest.TestCase):
    def test_admitted_evidence_controls_and_continuity_remain_distinct(self)->None:
        from co2.runtime import available_provider_implementations,ProviderAuthority,ResourceSnapshot
        if 'co2.bounded-expression' not in available_provider_implementations():self.skipTest('optional expression provider')
        from co2.integrations.bounded_expression import expression_installation,PROFILE
        for durable in [False,True] if c.persistence_available() else [False]:
            with tempfile.TemporaryDirectory() as directory:
                path=Path(directory)/'provider.db'
                core=c.Coherence.create_durable_with_dependency_equivalence(path) if durable else c.Coherence.with_dependency_equivalence()
                core.register_resource('input','1');core.register_mandatory_resource('code','1');admin=ProviderAuthority(core)
                provider=admin.enroll(expression_installation(),'expr',configuration_version='1',profiles=[PROFILE])
                def execute()->c.ComputationRecord:
                    run=provider.prepare('agent',b'(read 0)',profile=PROFILE,resources=[ResourceSnapshot('input','1',b'7')]);return admin.admit(run,provider.execute(run))
                first=execute();artifact=first.artifact.id
                core.begin_contracted('consumer','consumer',resources=['code'],artifacts=[artifact],contracts=[c.TrustedOutputContract(artifact_inputs=((artifact,E),),mandatory_controls=('code',))], execution=D);core.complete('consumer','consumer',b'decision')
                execute();w=core.reconcile_reuse('consumer').witness;self.assertIsNotNone(w);self.assertIsNone(core.record('consumer').provenance.evidence)
                self.assertEqual(core.record(artifact).provenance.evidence,first.provenance.evidence);self.assertIs(first.provenance.assurance,c.DependencyAssurance.SCOPED_RUNTIME_ENFORCED)
                admin.revoke('expr');self.assertIs(core.assess_reuse('consumer').eligibility.kind,c.ReuseEligibilityKind.INELIGIBLE)
                if durable:
                    core.close();core=c.Coherence.open_durable_with_dependency_equivalence(path)
                    for resource in core.authority_status().pending_sources:core.reconcile_source(resource,'1')
                    core.acknowledge_durable_equivalence_recovery();self.assertEqual(core.historical_artifact(artifact).record,first)
                core.close()
    def test_provider_recovery_requires_owner_decision(self)->None:
        from co2.runtime import available_provider_implementations,ProviderAuthority
        if not c.persistence_available() or 'co2.bounded-expression' not in available_provider_implementations():self.skipTest('optional durable provider build')
        from co2.integrations.bounded_expression import expression_installation,PROFILE
        with tempfile.TemporaryDirectory() as directory:
            path=Path(directory)/'provider.db';core=c.Coherence.create_durable_with_dependency_equivalence(path)
            admin=ProviderAuthority(core);admin.enroll(expression_installation(),'expr',configuration_version='1',profiles=[PROFILE]);core.close()
            core=c.Coherence.open_durable_with_dependency_equivalence(path)
            with self.assertRaises(c.InvalidReconciliationError):core.acknowledge_durable_equivalence_recovery()
            admin=ProviderAuthority(core);admin.enroll(expression_installation(),'expr',configuration_version='2',profiles=[PROFILE]);core.acknowledge_durable_equivalence_recovery();core.close()

@unittest.skipUnless(os.environ.get('CO2_EQ_PARITY_BIN'),'native parity binary supplied at validation checkpoint')
class EquivalenceParityTests(unittest.TestCase):
    def test_native_python_equivalence_observations(self)->None:
        fixture=EquivalenceTests();core=fixture.memory();core.register_resource('data','1');core.register_mandatory_resource('code','1');lines=[]
        for n in range(1,4):
            fixture.source(core,n)
            if n==1:fixture.consumer(core)
            else:core.reconcile_reuse('B1')
            v=core.current_validity('B1');p=v.coordinates;lines.append(f'coordinates|{p.artifact_generation}|{p.value_revision}|{p.continuity_epoch}|{p.mandatory_guard_revision}|{str(v.original_snapshot_current).lower()}')
        core.collect_with_witness_budget(1);s=core.equivalence_statistics();lines.append(f'retention|{s.retained_records}|{s.retained_witnesses}|{s.reclaimed_witnesses}|{str(core.continuity_witness("B1",2) is not None).lower()}')
        core.register_resource('code','2');reason=core.assess_reuse('B1').eligibility.reason;assert reason is not None
        camel=''.join(word.capitalize() for word in reason.value.split('_'));lines.append('eligibility|Ineligible('+camel+')')
        result=subprocess.run([os.environ['CO2_EQ_PARITY_BIN'],'--equivalence'],check=True,capture_output=True,text=True)
        self.assertEqual(result.stdout.splitlines(),lines)

if __name__=='__main__':unittest.main()
