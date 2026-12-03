"""Public binding parity for atomic identities and shared action planning."""
from dataclasses import fields, replace
from concurrent.futures import ThreadPoolExecutor
from typing import Any, cast
import unittest
from co2 import (Coherence, LifecycleConfig, IdentityKind, ReservedIdentity,
                 CapacityExceededError, ExecutionKind, PlanPolicy, PlanAction,
                 StaleDependencyError)

class ActionPlanningTests(unittest.TestCase):
    def test_typed_atomic_reservations_and_invalid_kind_preflight(self) -> None:
        c = Coherence(replace(LifecycleConfig.bounded(), max_outstanding_identities=3))
        with self.assertRaises(TypeError):
            c.new_identities([IdentityKind.ATTEMPT, cast(Any, 'artifact')])
        self.assertEqual(c.lifecycle_statistics().issued_identities, 0)
        values = c.new_identities([IdentityKind.ATTEMPT, IdentityKind.ARTIFACT])
        self.assertIsInstance(values[0], ReservedIdentity)
        self.assertEqual(tuple(v.kind for v in values), (IdentityKind.ATTEMPT, IdentityKind.ARTIFACT))
        with self.assertRaises(CapacityExceededError):
            c.new_identities([IdentityKind.EXECUTION, IdentityKind.ATTEMPT])
        self.assertEqual(c.lifecycle_statistics().outstanding_identities, 2)
        c.discard_identity(values[0].kind, values[0].value)
        c.discard_identity(values[1].kind, values[1].value)
        self.assertEqual(c.new_identities([]), ())

    def test_concurrent_bundles_have_distinct_ids(self) -> None:
        c = Coherence(LifecycleConfig(managed_identities=True))
        with ThreadPoolExecutor(8) as pool:
            bundles = list(pool.map(lambda _: c.new_identities([IdentityKind.ATTEMPT, IdentityKind.ARTIFACT]), range(128)))
        self.assertEqual(len({v.value for b in bundles for v in b}), 256)

    def test_lightweight_exact_headers_and_explicit_full_inspection(self) -> None:
        c = Coherence(LifecycleConfig.bounded())
        c.register_resource('r', '1')
        previous: str | None = None
        for i, kind in enumerate(ExecutionKind):
            a, b = c.new_identities([IdentityKind.ATTEMPT, IdentityKind.ARTIFACT])
            c.begin(a.value, f'node/{i}', resources=['r'] if previous is None else [],
                    artifacts=[] if previous is None else [previous], execution=kind)
            previous = c.complete(a.value, b.value, b'output').artifact.id
        for version in ['1', '2', '1']:
            c.register_resource('r', version)
            for policy in [PlanPolicy(), PlanPolicy(allow_probabilistic_recomputation=True)]:
                detailed = c.plan(policy)
                light = c.plan_actions(policy)
                self.assertEqual(len(detailed.steps), len(light.steps))
                for full, header in zip(detailed.steps, light.steps, strict=True):
                    for field in fields(header):
                        self.assertEqual(getattr(full, field.name), getattr(header, field.name))
                    self.assertEqual(c.explain_artifact(full.artifact, policy), full)
                    self.assertFalse(hasattr(header, 'causes'))
                if version == '2':
                    self.assertTrue(any(s.action is PlanAction.BLOCK for s in light.steps))
        for method in (c.plan, c.plan_actions):
            with self.assertRaises(TypeError): method(cast(Any, True))
        with self.assertRaises(TypeError): c.explain_artifact(cast(str, previous), cast(Any, True))

    def test_superseded_inspection_retains_immutable_record(self) -> None:
        c = Coherence()
        for a in ['first', 'second']:
            c.begin(a, 'c', execution=ExecutionKind.DETERMINISTIC)
            c.complete(a, a, b'equal')
        self.assertEqual(c.record('first').artifact.value, b'equal')
        with self.assertRaises(StaleDependencyError): c.explain_artifact('first')
