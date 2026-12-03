from __future__ import annotations
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
from typing import Any, cast
from co2 import ComputationRecord
from co2 import (Coherence, LifecycleConfig, RetentionPolicy, IdentityKind, ExecutionKind,
                 Co2Error, CapacityExceededError, InvalidIdentityError, DuplicateAttemptError, AbandonedAttemptError)

class LifecycleTests(unittest.TestCase):
    def test_ownership_abandonment_and_late_context(self) -> None:
        c=Coherence(LifecycleConfig.bounded())
        c.register_resource('r','1'); a=c.new_identity(IdentityKind.ATTEMPT); b=c.new_identity(IdentityKind.ARTIFACT)
        c.begin(a,'c',resources=['r']); context=c.context(a)
        c.abandon(a)
        with self.assertRaises(AbandonedAttemptError): c.complete(a,b,b'late')
        c.discard_identity(IdentityKind.ARTIFACT,b); c.collect()
        with self.assertRaises(Co2Error): context.resource('r')
        with self.assertRaises(DuplicateAttemptError): c.begin(a,'c')
        self.assertEqual(c.lifecycle_statistics().outstanding_identities,0)

    def test_configuration_and_typed_capacity_errors(self) -> None:
        for bad in (-1,True,1.5):
            with self.assertRaises(ValueError): Coherence(LifecycleConfig(max_records=cast(Any,bad)))
        c=Coherence(replace(LifecycleConfig.bounded(),max_resources=1))
        c.register_resource('r','1')
        with self.assertRaises(CapacityExceededError): c.register_resource('s','1')
        with self.assertRaises(InvalidIdentityError): c.begin('legacy','c')
        self.assertEqual(c.lifecycle_statistics().capacity_rejections,1)
        self.assertEqual(c.lifecycle_statistics().capacities['resources'].limit,1)

    def test_concurrent_out_of_order_managed_identities_and_collection(self) -> None:
        c=Coherence(LifecycleConfig.bounded()); gate=threading.Barrier(3)
        def work(name: str) -> ComputationRecord:
            a=c.new_identity(IdentityKind.ATTEMPT); b=c.new_identity(IdentityKind.ARTIFACT)
            c.begin(a,name,execution=ExecutionKind.DETERMINISTIC);gate.wait();return c.complete(a,b,b'good')
        with ThreadPoolExecutor(2) as pool:
            tasks=[pool.submit(work,n) for n in ('a','b')];gate.wait();c.collect()
            results=[f.result() for f in tasks]
        c.collect();self.assertEqual(len(c.plan().steps),2)
        for r in results:self.assertEqual(c.record(r.artifact.id),r)
        self.assertEqual(c.lifecycle_statistics().legacy_replay_identities,0)

    def test_repeated_provider_lifecycle_real_expression_runtime(self) -> None:
        from co2.runtime import available_provider_implementations,ProviderAuthority,ResourceSnapshot
        if 'co2.bounded-expression' not in available_provider_implementations():self.skipTest('expression native build feature')
        from co2.integrations.bounded_expression import expression_installation,PROFILE
        c=Coherence(LifecycleConfig.bounded());c.register_resource('r','1')
        owner=ProviderAuthority(c);p=owner.enroll(expression_installation(),'p',configuration_version='1',profiles=[PROFILE])
        first=None
        for i in range(200):
            run=p.prepare('sum',b'(read 0)',profile=PROFILE,resources=[ResourceSnapshot('r','1',b'7')])
            evidence=p.execute(run);owner.admit(run,evidence)
            if first is None:first=(run,evidence)
            if i%16==0:c.collect()
        c.collect();s=c.lifecycle_statistics()
        self.assertEqual((s.current_artifacts,s.provider_runs,s.retained_evidence),(1,0,1))
        self.assertEqual((s.legacy_replay_identities,s.outstanding_identities),(0,0))
        assert first is not None
        with self.assertRaises(Co2Error):owner.admit(*first)
        owner.revoke('p');c.collect();self.assertEqual(c.plan().steps[0].validity.value,'stale')

    def test_failed_provider_releases_unused_automatic_output_identity(self) -> None:
        from co2.runtime import available_provider_implementations,ProviderAuthority
        if 'co2.bounded-expression' not in available_provider_implementations():self.skipTest('expression native build feature')
        from co2.integrations.bounded_expression import expression_installation,PROFILE
        c=Coherence(LifecycleConfig.bounded());owner=ProviderAuthority(c)
        p=owner.enroll(expression_installation(),'p',configuration_version='1',profiles=[PROFILE])
        for _ in range(150):
            run=p.prepare('bad',b'(read 0)',profile=PROFILE)
            with self.assertRaises((Co2Error,ValueError)):p.execute(run)
            c.collect()
        self.assertEqual(c.lifecycle_statistics().outstanding_identities,0)
        self.assertEqual(c.lifecycle_statistics().provider_runs,0)

    def test_provider_access_and_run_capacities_fail_without_publication(self) -> None:
        from co2.runtime import available_provider_implementations,ProviderAuthority,ResourceSnapshot
        if 'co2.bounded-expression' not in available_provider_implementations():self.skipTest('expression native build feature')
        from co2.integrations.bounded_expression import expression_installation,PROFILE
        c=Coherence(replace(LifecycleConfig.bounded(),max_provider_accesses=1,max_provider_runs=1));c.register_resource('r','1')
        owner=ProviderAuthority(c);p=owner.enroll(expression_installation(),'p',configuration_version='1',profiles=[PROFILE])
        run=p.prepare('bad',b'(add (read 0) (read 0))',profile=PROFILE,resources=[ResourceSnapshot('r','1',b'1')])
        with self.assertRaises(CapacityExceededError):p.execute(run)
        with self.assertRaises(CapacityExceededError):p.prepare('bad',b'(read 0)',profile=PROFILE)
        self.assertEqual(c.lifecycle_statistics().outstanding_identities,0)
        self.assertEqual(c.lifecycle_statistics().current_artifacts,0)
        c.collect();self.assertEqual(c.lifecycle_statistics().provider_runs,0)
