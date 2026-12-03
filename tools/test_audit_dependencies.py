"""Focused release audit contracts; no product/runtime execution."""
from pathlib import Path
import json
import subprocess
import tempfile
import tomllib
import unittest
from unittest.mock import patch
from tools import audit_dependencies as audit
from tools.check_release import VARIANTS


class AuditContracts(unittest.TestCase):
    def test_every_native_variant_and_manifest_has_explicit_coverage(self):
        jobs = audit.configurations()
        self.assertEqual(len(jobs), len({name for name, _, _ in jobs}))
        for variant, features in VARIANTS.items():
            self.assertIn(('python-' + variant, 'bindings/python/Cargo.toml',
                           ('--features', ','.join(('extension-module', *features)))), jobs)
        for manifest in audit.MANIFESTS:
            self.assertTrue(any(m == manifest and flags == ('--all-features',) for _, m, flags in jobs))
        self.assertEqual(len(jobs), 21)

    def test_new_reviewed_lock_cannot_silently_escape_coverage(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            names = [str(Path(n).with_name('Cargo.lock')) for n in audit.MANIFESTS]
            (root/'release-manifest.txt').write_text('\n'.join(names))
            audit.verify_inventory(root)
            (root/'release-manifest.txt').write_text('\n'.join(names + ['new/Cargo.lock']))
            with self.assertRaisesRegex(ValueError, 'coverage'):
                audit.verify_inventory(root)

    def test_unused_locked_package_cannot_be_reported_as_checked(self):
        with tempfile.TemporaryDirectory() as directory:
            lock = Path(directory)/'Cargo.lock'
            lock.write_text('[[package]]\nname="covered"\nversion="1.0.0"\n')
            graph = {'packages': [{'name': 'covered', 'version': '1.0.0', 'source': None}]}
            self.assertEqual(audit.lock_coverage(lock, graph)['locked_packages'], 1)
            lock.write_text(lock.read_text()+'[[package]]\nname="missed"\nversion="2.0.0"\n')
            with self.assertRaisesRegex(ValueError, 'unchecked locked packages'):
                audit.lock_coverage(lock, graph)

    def test_all_security_licence_source_and_ban_checks_use_locked_unfiltered_graph(self):
        with tempfile.TemporaryDirectory() as directory:
            graph = Path(directory)/'graph.json'
            graph.write_text(json.dumps({"workspace_root": directory}))
            out = Path(directory)/'result.jsonl'
            def run(command, **kwargs):
                self.assertIn('--locked', command)
                self.assertIn('--offline', command)
                self.assertNotIn('--target', command)
                self.assertNotIn('--allow', command)
                self.assertEqual(command[-4:], list(audit.CHECKS))
                kwargs['stdout'].write(json.dumps({'type':'log','fields':{'message':'gathered 0 crates in 1ms'}})+'\n')
                kwargs['stdout'].write(json.dumps({'type':'summary','fields':{k:{'errors':0} for k in audit.CHECKS}})+'\n')
                return subprocess.CompletedProcess(command, 0)
            with patch.object(audit.subprocess, 'run', side_effect=run):
                self.assertEqual(audit.check_graph(graph, Path('policy'), out)['returncode'], 0)

    def test_success_without_a_complete_summary_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            graph = Path(directory)/'graph.json'
            graph.write_text(json.dumps({'workspace_root': directory}))
            with patch.object(audit.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0)):
                with self.assertRaisesRegex(ValueError, 'complete check summaries'):
                    audit.check_graph(graph, Path('policy'), Path(directory)/'result')

    def test_nonzero_advisory_exit_is_never_downgraded(self):
        with tempfile.TemporaryDirectory() as directory:
            graph = Path(directory)/'graph.json'
            graph.write_text(json.dumps({'workspace_root': directory}))
            with patch.object(audit.subprocess, 'run', return_value=subprocess.CompletedProcess([], 1)):
                self.assertEqual(audit.check_graph(graph, Path('policy'), Path(directory)/'result')['returncode'], 1)

    def test_database_override_does_not_change_policy(self):
        root = Path(__file__).resolve().parents[1]
        policy = tomllib.loads((root/'deny.toml').read_text())
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            effective = tomllib.loads(audit.effective_policy(root, out, out/'db').read_text())
            effective['advisories'].pop('db-path')
            self.assertEqual(effective, policy)
        advisories = policy['advisories']
        self.assertEqual(advisories['ignore'], [])
        self.assertEqual(advisories['unsound'], 'all')
        self.assertEqual(advisories['unmaintained'], 'all')
        self.assertFalse(advisories['disable-yank-checking'])
        self.assertEqual(advisories['yanked'], 'warn')
        self.assertEqual(advisories['db-urls'], ['https://github.com/RustSec/advisory-db'])
        self.assertEqual(policy['sources'], {'unknown-registry':'deny','unknown-git':'deny'})

    def test_full_lock_projection_changes_only_audit_roots(self):
        graph = {'packages':[{'id':'root','version':'1.0'}, {'id':'optional','version':'2.0'}],
                 'resolve':{'root':'root','nodes':[{'id':'root','deps':[]},{'id':'optional','deps':[]}]},
                 'workspace_members':['root'],'workspace_default_members':['root']}
        projected = audit.full_lock_view(graph)
        self.assertEqual(projected['workspace_members'], ['root','optional'])
        self.assertIsNone(projected['resolve']['root'])
        projected['workspace_members'] = graph['workspace_members']
        projected['workspace_default_members'] = graph['workspace_default_members']
        projected['resolve']['root'] = graph['resolve']['root']
        self.assertEqual(projected, graph)
        self.assertEqual(graph['workspace_members'], ['root'])
        graph['resolve']['nodes'].pop()
        with self.assertRaisesRegex(ValueError, 'without resolved nodes'):
            audit.full_lock_view(graph)

    def test_unpinned_scanner_version_rejects_before_creating_reports(self):
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)/'never-created'
            with patch('sys.argv', ['audit_dependencies.py','--out',str(out)]), \
                 patch.object(audit.subprocess, 'check_output', return_value='cargo-deny 0.22.3\n'):
                with self.assertRaises(SystemExit) as caught:
                    audit.main()
            self.assertEqual(caught.exception.code, 2)
            self.assertFalse(out.exists())


if __name__ == '__main__':
    unittest.main()
