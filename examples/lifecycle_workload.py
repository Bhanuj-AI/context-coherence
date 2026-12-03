"""Lifecycle validation, deterministic native provider; no model/network calls.

Run both configurations in separate processes so RSS high-water marks are comparable.
"""
from __future__ import annotations
import argparse
from collections.abc import Mapping
from dataclasses import fields, is_dataclass, replace
import json
import os
from pathlib import Path
import platform
import resource
import subprocess
import sys
import time

from co2 import Coherence, Co2Error, IdentityKind, LifecycleConfig, PlanAction
from co2.runtime import ProviderAuthority, ResourceSnapshot
from co2.integrations.bounded_expression import expression_installation, PROFILE


def plain(value):
    if is_dataclass(value): return {f.name: plain(getattr(value, f.name)) for f in fields(value)}
    if isinstance(value, Mapping): return {k: plain(v) for k, v in value.items()}
    return value


def rss():
    # ps RSS is KiB on this macOS/Linux boundary; ru_maxrss differs by platform.
    current = int(subprocess.check_output(['ps', '-o', 'rss=', '-p', str(os.getpid())], text=True).strip()) * 1024
    peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    return {'rss_bytes': current, 'peak_rss_bytes': int(peak if sys.platform == 'darwin' else peak * 1024)}


def trial(attempts: int, enabled: bool, interval: int):
    config = (replace(LifecycleConfig.bounded(), max_records=interval+4, max_attempts=interval+4, max_provider_runs=interval+4)
              if enabled else LifecycleConfig(managed_identities=True))
    core = Coherence(config)
    core.register_resource('input', 'v0')
    owner = ProviderAuthority(core)
    provider = owner.enroll(expression_installation(), 'expression', configuration_version='1', profiles=[PROFILE])
    workload = b'(add (read 0) (const 1))'
    source = 0
    samples = []
    cleanup_seconds = planning_seconds = 0.0
    start = time.perf_counter()
    first = None
    first_record = None
    first_evidence = None
    for i in range(attempts):
        if i % 97 == 0:
            source += 1
            core.register_resource('input', f'v{source}')
            if i:
                started = time.perf_counter()
                assert core.plan().steps[0].action is PlanAction.RECOMPUTE
                planning_seconds += time.perf_counter() - started
        run = provider.prepare('sum', workload, profile=PROFILE,
                               resources=[ResourceSnapshot('input', f'v{source}', str(source).encode())])
        evidence = provider.execute(run)
        record = owner.admit(run, evidence)
        assert record.artifact.value == str(source+1).encode()
        if first is None:
            first, first_record, first_evidence = run, record, evidence
        if (i+1) % interval == 0 or i+1 == attempts:
            started = time.perf_counter()
            core.collect()
            cleanup_seconds += time.perf_counter() - started
            started = time.perf_counter()
            assert core.plan().steps[0].action is PlanAction.REUSE
            planning_seconds += time.perf_counter() - started
            if i+1 == attempts or (i+1) % max(interval, (attempts//10//interval)*interval) == 0:
                samples.append({'attempts': i+1, 'state': plain(core.lifecycle_statistics()), 'process': rss()})
    elapsed = time.perf_counter() - start
    rejected = 0
    assert first is not None and first_record is not None
    # Real old native execution evidence and exact old attempt/artifact identities.
    for action in (lambda: owner.admit(first, first_evidence),
                   lambda: core.begin(first.attempt, 'sum'),
                   lambda: core.complete(first.attempt, first_record.artifact.id, b'substitution')):
        try: action()
        except Co2Error: rejected += 1
        else: raise AssertionError('replay was accepted')
    assert rejected == 3
    return {'retention_enabled': enabled, 'attempts': attempts, 'actual_provider_executions': attempts,
            'periodic_source_changes': source, 'cleanup_interval': interval, 'cleanup_seconds': cleanup_seconds,
            'planning_seconds': planning_seconds, 'elapsed_seconds': elapsed, 'replay_rejections': rejected,
            'correct_outputs': attempts, 'final_state': plain(core.lifecycle_statistics()), 'samples': samples,
            'process': rss(), 'memory_note': 'Measured process RSS/peak, not allocator-exact Core memory. Logical payload is separately counted; Salsa fields/metadata omit allocator/heap/page slack.'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--attempts', type=int, default=10000)
    parser.add_argument('--interval', type=int, default=64)
    parser.add_argument('--child', choices=['disabled','enabled'])
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    if args.attempts < 1 or not 1 <= args.interval <= 10000: parser.error('positive attempts and interval 1..10000 required')
    if args.child:
        result = trial(args.attempts, args.child == 'enabled', args.interval)
    else:
        result = {'workload': 'provider-lifecycle', 'python': platform.python_version(), 'platform': platform.platform(),
                  'source': 'actual deterministic expression provider and Co2 authority; separate child processes; no LLM calls',
                  'trials': [json.loads(subprocess.check_output([sys.executable, __file__, '--attempts', str(args.attempts), '--interval', str(args.interval), '--child', mode], text=True)) for mode in ('disabled','enabled')]}
    data = json.dumps(result, indent=2)
    if args.output: args.output.write_text(data+'\n')
    else: print(data)


if __name__ == '__main__': main()
