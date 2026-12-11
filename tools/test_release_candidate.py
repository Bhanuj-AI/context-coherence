"""Adversarial release-tooling tests; fixture wheels are never executable/published."""
from __future__ import annotations
import base64
import copy
import csv
from datetime import timedelta
import hashlib
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import urllib.error
import zipfile
from tools import release_candidate as rc

COMMIT = 'a' * 40
VERSION = '0.1.1'


def archive(path: Path, values: dict[str, bytes]) -> None:
    with tarfile.open(path, 'w:gz') as target:
        for name, value in values.items():
            entry = tarfile.TarInfo(name);entry.size = len(value);target.addfile(entry, io.BytesIO(value))


def make_wheel(path: Path, hashes: dict[str, str], *, version: str = VERSION, tag: str | None = None) -> None:
    tag = tag or path.name.removeprefix(f'context_coherence-{VERSION}-').removesuffix('.whl')
    prefix = f'context_coherence-{version}.dist-info/'
    values = {
        prefix+'METADATA': f'Metadata-Version: 2.4\nName: {rc.PROJECT}\nVersion: {version}\nRequires-Python: >=3.11,<3.15\n'.encode(),
        prefix+'WHEEL': f'Wheel-Version: 1.0\nRoot-Is-Purelib: false\nTag: {tag}\n'.encode(),
        'co2/_native.fixture.so': b'archive fixture, never executed',
    }
    record = io.StringIO();writer = csv.writer(record)
    for name, value in values.items():writer.writerow([name,'sha256='+base64.urlsafe_b64encode(hashlib.sha256(value).digest()).decode().rstrip('='),len(value)])
    writer.writerow([prefix+'RECORD','','']);values[prefix+'RECORD']=record.getvalue().encode()
    with zipfile.ZipFile(path,'w') as z:
        for name,value in values.items():z.writestr(name,value)
    path.with_suffix('.build.json').write_text(json.dumps({'schema':1,'distribution':rc.PROJECT,'artifact':path.name,'artifact_sha256':rc.digest(path),'variant':'base','features':[],'version':version,'public_index_candidate':True,'source_files':[{'path':n,'sha256':h} for n,h in hashes.items()],'source_sha256':hashlib.sha256(json.dumps(hashes,sort_keys=True).encode()).hexdigest()}))
    if 'manylinux' in path.name:path.with_suffix('.auditwheel.txt').write_text(path.name+' is consistent with the following platform tag:\n"'+tag.split('-',2)[2]+'"\n')


class CandidateContracts(unittest.TestCase):
    def setUp(self) -> None:
        self.temp=tempfile.TemporaryDirectory();self.addCleanup(self.temp.cleanup);self.root=Path(self.temp.name);self.inputs=self.root/'inputs';self.inputs.mkdir()
        self.hashes={'README.md':hashlib.sha256(b'Co2 fixture\n').hexdigest()}
        source=self.inputs/'context_coherence-0.1.1.tar.gz'
        archive(source,{'context_coherence-0.1.1/README.md':b'Co2 fixture\n','context_coherence-0.1.1/PKG-INFO':b'Metadata-Version: 2.4\nName: context-coherence\nVersion: 0.1.1\nRequires-Python: >=3.11,<3.15\n'})
        (self.inputs/'source.build.json').write_text(json.dumps({'schema':1,'sdist':source.name,'sha256':rc.digest(source),'source_files':[{'path':n,'sha256':h} for n,h in self.hashes.items()]}))
        for name in rc.wheel_names(VERSION):make_wheel(self.inputs/name,self.hashes)
        self.bundle=self.root/'bundle'

    def assemble(self) -> str:
        return rc.assemble(self.inputs,self.bundle,COMMIT,VERSION,42,1,self.hashes)

    def rewrite(self, mutate) -> str:
        p=self.bundle/'candidate.json';d=rc.load(p);mutate(d);p.write_text(json.dumps(d));return rc.digest(p)

    def validate(self,digest: str) -> dict:
        return rc.validate_bundle(self.bundle,digest,COMMIT,VERSION,self.hashes)

    def test_complete_base_matrix_and_source_binding(self) -> None:
        value=self.assemble();self.assertEqual(self.validate(value)['run_id'],42)
        self.assertEqual(len(list((self.bundle/'dist').iterdir())),13)
        self.assertEqual(len(rc.expected_paths(VERSION)),34)

    def test_missing_or_extra_wheel_rejects_before_sealing(self) -> None:
        p=next(self.inputs.glob('*.whl'));p.unlink()
        with self.assertRaisesRegex(ValueError,'complete base'):self.assemble()

    def test_feature_variant_cannot_use_base_identity(self) -> None:
        p=next(self.inputs.glob('*.whl'));s=p.with_suffix('.build.json');d=rc.load(s);d.update(variant='persistence',features=['persistence']);s.write_text(json.dumps(d))
        with self.assertRaisesRegex(ValueError,'only base'):rc.validate_wheel(p,self.hashes,VERSION)

    def test_source_inventory_must_match_exact_commit(self) -> None:
        p=next(self.inputs.glob('*.whl'));s=p.with_suffix('.build.json');d=rc.load(s);d['source_files'][0]['sha256']='0'*64;s.write_text(json.dumps(d))
        with self.assertRaisesRegex(ValueError,'source differs'):rc.validate_wheel(p,self.hashes,VERSION)

    def test_source_canonical_digest_cannot_be_substituted(self) -> None:
        p=next(self.inputs.glob('*.whl'));s=p.with_suffix('.build.json');d=rc.load(s);d['source_sha256']='0'*64;s.write_text(json.dumps(d))
        with self.assertRaisesRegex(ValueError,'source digest'):rc.validate_wheel(p,self.hashes,VERSION)

    def test_wrong_metadata_version_rejects(self) -> None:
        p=next(self.inputs.glob('*.whl'));make_wheel(p,self.hashes,version='0.2.0')
        with self.assertRaises(ValueError):rc.validate_wheel(p,self.hashes,VERSION)

    def test_wheel_metadata_tag_must_match_filename(self) -> None:
        p=next(self.inputs.glob('*.whl'));make_wheel(p,self.hashes,tag='cp314-cp314-linux_x86_64')
        with self.assertRaisesRegex(ValueError,'metadata tags'):rc.validate_wheel(p,self.hashes,VERSION)

    def test_linux_report_must_exist_and_match_tag(self) -> None:
        p=next(self.inputs.glob('*manylinux*.whl'));p.with_suffix('.auditwheel.txt').write_text('unsupported platform')
        with self.assertRaisesRegex(ValueError,'portability'):rc.validate_wheel(p,self.hashes,VERSION)

    def test_unsupported_platform_and_local_versions_reject(self) -> None:
        for name in ['context_coherence-0.1.1-cp314-cp314-linux_x86_64.whl','context_coherence-0.1.1+native.persistence-cp314-cp314-manylinux_2_34_x86_64.whl']:
            with self.assertRaisesRegex(ValueError,'unsupported wheel'):rc.validate_wheel(self.inputs/name,self.hashes,VERSION)

    def test_manifest_hash_must_match_owner_input(self) -> None:
        self.assemble()
        with self.assertRaisesRegex(ValueError,'manifest substitution'):self.validate('0'*64)

    def test_expired_or_extended_lifetime_rejects(self) -> None:
        self.assemble()
        for change in [lambda d:d.update(expires_at=(rc.now()-timedelta(seconds=1)).isoformat()),lambda d:d.update(expires_at=(rc.now()+timedelta(days=9)).isoformat())]:
            with self.assertRaisesRegex(ValueError,'lifetime'):self.validate(self.rewrite(change))

    def test_identity_schema_and_unknown_fields_reject(self) -> None:
        self.assemble();original=(self.bundle/'candidate.json').read_bytes()
        changes=[{'repository':'foreign/project'},{'source_commit':'b'*40},{'version':'0.2.0'},{'schema':2},{'schema':True},{'run_attempt':True},{'source_ref':'refs/tags/v0.1.1'},{'unreviewed':True}]
        for change in changes:
            (self.bundle/'candidate.json').write_bytes(original)
            with self.subTest(change=change),self.assertRaises(ValueError):self.validate(self.rewrite(lambda d:d.update(change)))

    def test_file_substitution_or_unlisted_payload_rejects(self) -> None:
        value=self.assemble();p=next((self.bundle/'dist').glob('*.whl'));original=p.read_bytes();p.write_bytes(b'substitution')
        with self.assertRaisesRegex(ValueError,'file substitution'):self.validate(value)
        p.write_bytes(original);(self.bundle/'dist/other.whl').write_bytes(b'x')
        with self.assertRaisesRegex(ValueError,'unlisted'):self.validate(value)

    def test_duplicate_and_unsafe_manifest_paths_reject(self) -> None:
        self.assemble();original=(self.bundle/'candidate.json').read_bytes()
        for change in [lambda d:d['files'].append(d['files'][0]),lambda d:d['files'][0].update(path='../escape'),lambda d:d['files'].pop()]:
            (self.bundle/'candidate.json').write_bytes(original)
            with self.assertRaises(ValueError):self.validate(self.rewrite(change))

    def test_symlinked_package_rejects(self) -> None:
        value=self.assemble();p=next((self.bundle/'dist').glob('*.whl'));original=self.root/'original.whl';p.rename(original);p.symlink_to(original)
        with self.assertRaisesRegex(ValueError,'path'):self.validate(value)

    def test_source_payload_missing_or_substituted_rejects(self) -> None:
        p=self.inputs/'context_coherence-0.1.1.tar.gz';archive(p,{'context_coherence-0.1.1/README.md':b'changed'})
        side=self.inputs/'source.build.json';d=rc.load(side);d['sha256']=rc.digest(p);side.write_text(json.dumps(d))
        with self.assertRaisesRegex(ValueError,'source bytes'):rc.validate_source(p,side,self.hashes,VERSION)

    def test_duplicate_json_fields_and_inventory_paths_reject(self) -> None:
        p=self.root/'json';p.write_text('{"schema":1,"schema":2}')
        with self.assertRaisesRegex(ValueError,'duplicate JSON'):rc.load(p)
        with self.assertRaisesRegex(ValueError,'duplicate source'):rc.source_map([{'path':'x','sha256':'0'*64}]*2)

    def test_testpypi_complete_exact_reuse_only(self) -> None:
        self.assemble();data={'info':{'name':rc.PROJECT,'version':VERSION},'urls':[{'filename':p.name,'digests':{'sha256':rc.digest(p)},'yanked':False} for p in (self.bundle/'dist').iterdir()]}
        with patch.object(rc,'request_json',return_value=data):self.assertEqual(rc.index_state(self.bundle,'testpypi',VERSION),'present')
        for change in [lambda d:d['urls'].pop(),lambda d:d['urls'][0]['digests'].update(sha256='0'*64),lambda d:d['urls'][0].update(yanked=True)]:
            changed=copy.deepcopy(data);change(changed)
            with patch.object(rc,'request_json',return_value=changed),self.assertRaises(ValueError):rc.index_state(self.bundle,'testpypi',VERSION)
        with patch.object(rc,'request_json',return_value=data),self.assertRaisesRegex(ValueError,'already exists'):rc.index_state(self.bundle,'pypi',VERSION)

    def test_index_absence_never_counts_as_validation(self) -> None:
        with patch.object(rc,'request_json',return_value=None):
            self.assertEqual(rc.index_state(self.bundle,'pypi',VERSION),'absent')
            with self.assertRaisesRegex(ValueError,'not yet visible'):rc.index_state(self.bundle,'testpypi',VERSION,present=True)


class GitHubContracts(unittest.TestCase):
    def setUp(self) -> None:
        self.run={'id':42,'actor':{'login':'owner','type':'User'},'triggering_actor':{'login':'owner','type':'User'},'repository':{'full_name':rc.REPOSITORY},'head_repository':{'full_name':rc.REPOSITORY},'path':rc.WORKFLOW,'event':'workflow_dispatch','head_branch':'main','head_sha':COMMIT,'status':'completed','conclusion':'success','run_attempt':1,'created_at':rc.now().isoformat()}
        self.jobs={'total_count':len(rc.JOBS),'jobs':[{'name':n,'status':'completed','conclusion':'success'} for n in rc.JOBS]}
        self.artifacts={'total_count':1,'artifacts':[{'id':17,'name':'release-candidate-42-1','expired':False,'expires_at':(rc.now()+timedelta(days=1)).isoformat(),'digest':'sha256:'+'0'*64}]}

    def response(self,path: str) -> dict:
        if path=='actions/runs/42':return self.run
        if path.startswith('collaborators/') and path.endswith('/permission'):return {'permission':'admin','user':{'login':path.split('/')[1]}}
        if '/jobs?' in path:return self.jobs
        if '/artifacts?' in path:return self.artifacts
        if path.startswith('actions/workflows/ci.yml/runs?'):return {'workflow_runs':[{'id':7,'head_sha':COMMIT,'head_branch':'main','status':'completed','conclusion':'success'}]}
        if path.endswith('/deployment-branch-policies'):return {'branch_policies':[{'name':'main','type':'branch'}]}
        if path.startswith('environments/'):return {'id':11,'can_admins_bypass':False,'deployment_branch_policy':{'protected_branches':False,'custom_branch_policies':True},'protection_rules':[{'type':'required_reviewers','reviewers':[{'type':'User','reviewer':{'login':'owner'}}]}]}
        raise AssertionError(path)

    def test_successful_run_complete_unfiltered_ci_and_owner_controls(self) -> None:
        with patch.object(rc,'github',side_effect=self.response):self.assertEqual(rc.validate_run(42,COMMIT)[1]['id'],17)

    def test_foreign_failed_stale_wrong_ref_or_event_run_rejects(self) -> None:
        original=copy.deepcopy(self.run)
        changes=[{'repository':{'full_name':'foreign/repo'}},{'head_repository':{'full_name':'foreign/repo'}},{'conclusion':'failure'},{'status':'in_progress'},{'head_sha':'b'*40},{'head_branch':'topic'},{'event':'pull_request'},{'path':'.github/workflows/other.yml'},{'created_at':(rc.now()-timedelta(days=8)).isoformat()}]
        for change in changes:
            self.run=copy.deepcopy(original);self.run.update(change)
            with self.subTest(change=change),patch.object(rc,'github',side_effect=self.response),self.assertRaises(ValueError):rc.validate_run(42,COMMIT)

    def test_rerun_cannot_substitute_execution_attempt(self) -> None:
        with patch.object(rc,'github',side_effect=self.response),self.assertRaisesRegex(ValueError,'attempt changed'):rc.validate_run(42,COMMIT,2)

    def test_failed_skipped_or_incomplete_candidate_jobs_reject(self) -> None:
        for status in ['skipped','failure','cancelled']:
            self.jobs['jobs'][0]['conclusion']=status
            with patch.object(rc,'github',side_effect=self.response),self.assertRaisesRegex(ValueError,'job failed'):rc.validate_run(42,COMMIT)
        self.jobs['total_count']-=1
        with patch.object(rc,'github',side_effect=self.response),self.assertRaisesRegex(ValueError,'incomplete'):rc.validate_run(42,COMMIT)

    def test_expired_missing_or_ambiguous_artifact_rejects(self) -> None:
        self.artifacts['artifacts'][0]['expired']=True
        with patch.object(rc,'github',side_effect=self.response),self.assertRaisesRegex(ValueError,'expired'):rc.validate_run(42,COMMIT)
        self.artifacts['artifacts']=[]
        with patch.object(rc,'github',side_effect=self.response),self.assertRaisesRegex(ValueError,'missing'):rc.validate_run(42,COMMIT)

    def test_latest_push_failure_cannot_hide_behind_older_success(self) -> None:
        def response(path):
            data = self.response(path)
            if path.startswith('actions/workflows/ci.yml/runs?'):
                data['workflow_runs'].append({'id': 8, 'head_sha': COMMIT, 'head_branch': 'main', 'status': 'completed', 'conclusion': 'failure'})
            return data
        with patch.object(rc, 'github', side_effect=response), self.assertRaisesRegex(ValueError, 'source CI not successful'):
            rc.validate_run(42, COMMIT)

    def test_push_ci_from_another_commit_or_branch_cannot_qualify(self) -> None:
        for changes in [{'head_sha': 'b' * 40}, {'head_branch': 'topic'}]:
            def response(path):
                data = self.response(path)
                if path.startswith('actions/workflows/ci.yml/runs?'):
                    data['workflow_runs'][0].update(changes)
                return data
            with self.subTest(changes=changes), patch.object(rc, 'github', side_effect=response), self.assertRaisesRegex(ValueError, 'source CI missing'):
                rc.validate_run(42, COMMIT)

    def test_filtered_routine_success_cannot_replace_full_candidate_validation(self) -> None:
        job = next(j for j in self.jobs['jobs'] if j['name'] == 'full-ci / google_adk / google_adk (3.11)')
        for result in ['skipped', 'failure', 'cancelled']:
            job['conclusion'] = result
            with self.subTest(result=result), patch.object(rc, 'github', side_effect=self.response), self.assertRaisesRegex(ValueError, 'job failed'):
                rc.validate_run(42, COMMIT)
        self.jobs['jobs'] = [j for j in self.jobs['jobs'] if not j['name'].startswith('full-ci / ')]
        self.jobs['total_count'] = len(self.jobs['jobs'])
        with patch.object(rc, 'github', side_effect=self.response), self.assertRaisesRegex(ValueError, 'incomplete'):
            rc.validate_run(42, COMMIT)

    def test_environment_broad_ref_rejects(self) -> None:
        def response(path):
            data = self.response(path)
            if path.endswith('/deployment-branch-policies'):
                data['branch_policies'] = [{'name': '*', 'type': 'branch'}]
            return data
        with patch.object(rc, 'github', side_effect=response), self.assertRaisesRegex(ValueError, 'branch restriction'):
            rc.validate_run(42, COMMIT)

    def test_source_inventory_requires_exact_clean_commit(self) -> None:
        with tempfile.TemporaryDirectory() as directory,patch.object(rc.subprocess,'check_output',return_value='b'*40+'\n'):
            with self.assertRaisesRegex(ValueError,'checkout'):rc.inventory(COMMIT,Path(directory))

    def test_redirect_and_http_error_fail_closed(self) -> None:
        def opener(handler):
            handler().redirect_request(None,None,302,'redirect',{},'https://untrusted.invalid')
        with patch.object(rc.urllib.request,'build_opener',side_effect=opener),self.assertRaisesRegex(ValueError,'redirect'):rc.request_json('https://pypi.org/pypi/context-coherence/0.1.1/json')
        error=urllib.error.HTTPError('https://pypi.org',503,'error',{},None)
        with patch.object(rc.urllib.request,'build_opener') as make:
            make.return_value.open.side_effect=error
            with self.assertRaisesRegex(ValueError,'HTTP 503'):rc.request_json('https://pypi.org',missing=True)


class WorkflowContracts(unittest.TestCase):
    def test_publisher_is_manual_uses_oidc_only_in_two_publish_jobs_and_never_builds(self) -> None:
        text=(Path(__file__).resolve().parents[1]/'.github/workflows/release.yml').read_text()
        self.assertIn('workflow_dispatch:',text);self.assertNotIn('workflow_run:',text);self.assertEqual(text.count('id-token: write'),2)
        self.assertNotIn('pip install maturin',text);self.assertNotIn('maturin build',text);self.assertNotIn('password:',text)
        self.assertEqual(text.count('attestations: true'),2);self.assertEqual(text.count('skip-existing: false'),2)
        self.assertIn('needs: [verify, testpypi, validate-testpypi]',text);self.assertIn('cancel-in-progress: false',text)
        self.assertIn('cmp "$wheel"',text);self.assertIn('--no-deps --only-binary=:all:',text)

    def test_candidate_reuses_canonical_source_preserves_native_and_audit_gates(self) -> None:
        text=(Path(__file__).resolve().parents[1]/'.github/workflows/release-candidate.yml').read_text()
        self.assertEqual(text.count('python tools/prepare_source.py'),1)
        self.assertIn('needs: [source, memory, native, audits, full-ci]',text)
        self.assertIn('cargo-deny-0.22.2.lock', text)
        self.assertIn('cargo-deny-0.22.2.sha256', text)
        self.assertIn('sha256sum --check', text)
        self.assertIn('cargo install --path "$scanner_dir" --locked', text)
        self.assertIn(
            '--tool-manifest "$RUNNER_TEMP/cargo-deny-0.22.2/Cargo.toml"',
            text,
        )
        self.assertNotIn('self-hosted',text);self.assertIn('python -m auditwheel show',text)
        self.assertIn('label: macos-arm64-apfs',text)
        self.assertEqual(rc.JOBS, {'source', 'audits', 'assemble', 'native-macos-arm64-apfs'} |
                         {f'memory-{host}-{py}' for host in rc.PLATFORMS for py in rc.PYTHONS} |
                         {'full-ci / ' + name for name in rc.FULL_CI_JOBS})
        self.assertEqual(len(rc.JOBS), 32)
        self.assertIn('full: true', text)

class DispatchApprovalContracts(unittest.TestCase):
    def metadata(self):
        return {'id':42,'repository':{'full_name':rc.REPOSITORY},'head_repository':{'full_name':rc.REPOSITORY},'path':rc.WORKFLOW,'event':'workflow_dispatch','head_branch':'main','head_sha':COMMIT,'actor':{'login':'owner','type':'User'},'triggering_actor':{'login':'owner','type':'User'}}

    def response(self, run, permission='admin'):
        def get(path):
            if path == 'actions/runs/42': return run
            if path.startswith('collaborators/'):
                return {'permission':permission,'user':{'login':path.split('/')[1]}}
            raise AssertionError(path)
        return get

    def test_admin_dispatch_is_verified_from_github(self):
        run = self.metadata()
        with patch.object(rc,'github',side_effect=self.response(run)):
            self.assertEqual(rc.validate_dispatch(42,COMMIT,rc.WORKFLOW),run)

    def test_write_maintain_read_and_revoked_permissions_reject(self):
        for role in ['write','maintain','read','none']:
            with self.subTest(role=role), patch.object(rc,'github',side_effect=self.response(self.metadata(),role)), self.assertRaisesRegex(ValueError,'administrator'):
                rc.validate_dispatch(42,COMMIT,rc.WORKFLOW)

    def test_foreign_source_workflow_ref_and_automated_events_reject(self):
        for change in [{'id':43},{'head_sha':'b'*40},{'path':rc.PUBLISH_WORKFLOW},{'event':'push'},{'event':'pull_request'},{'head_branch':'topic'},{'repository':{'full_name':'other/repo'}}]:
            run=self.metadata();run.update(change)
            with self.subTest(change=change),patch.object(rc,'github',side_effect=self.response(run)),self.assertRaises(ValueError):
                rc.validate_dispatch(42,COMMIT,rc.WORKFLOW)

    def test_missing_bot_and_substituted_actor_identity_reject(self):
        for actor in [{},{'login':'owner','type':'Bot'},{'login':'../escape','type':'User'}]:
            run=self.metadata();run['actor']=actor
            with patch.object(rc,'github',side_effect=self.response(run)),self.assertRaises(ValueError):rc.validate_dispatch(42,COMMIT,rc.WORKFLOW)
        with patch.object(rc,'github',side_effect=lambda path:self.metadata() if path=='actions/runs/42' else {'permission':'admin','user':{'login':'other'}}),self.assertRaises(ValueError):
            rc.validate_dispatch(42,COMMIT,rc.WORKFLOW)

    def test_non_admin_rerun_cannot_borrow_original_admin_identity(self):
        run=self.metadata();run['triggering_actor']={'login':'writer','type':'User'}
        get=self.response(run)
        with patch.object(rc,'github',side_effect=lambda path:{'permission':'write','user':{'login':'writer'}} if path=='collaborators/writer/permission' else get(path)),self.assertRaisesRegex(ValueError,'administrator'):
            rc.validate_dispatch(42,COMMIT,rc.WORKFLOW)

    def test_main_only_environments_still_required(self):
        def get(path):
            if path.endswith('/deployment-branch-policies'):return {'branch_policies':[{'name':'main','type':'branch'}]}
            return {'deployment_branch_policy':{'protected_branches':False,'custom_branch_policies':True},'protection_rules':[],'can_admins_bypass':True}
        with patch.object(rc,'github',side_effect=get):self.assertEqual(len(rc.validate_environments()),3)
        with patch.object(rc,'github',return_value={}),self.assertRaises(ValueError):rc.validate_environments()

class SourceInventoryContracts(unittest.TestCase):
    def test_inventory_binds_clean_commit_and_exact_tracked_allowlist(self) -> None:
        import subprocess
        with tempfile.TemporaryDirectory() as directory:
            root=Path(directory);(root/'README.md').write_bytes(b'reviewed')
            with patch.object(rc,'manifest',return_value=['README.md']),patch.object(rc.subprocess,'check_output',side_effect=[COMMIT+'\n',b'README.md\0',b'abc blob 8\nreviewed\n']),patch.object(rc.subprocess,'run',return_value=subprocess.CompletedProcess([],0)):
                self.assertEqual(rc.inventory(COMMIT,root),{'README.md':rc.digest(root/'README.md')})
            with patch.object(rc,'manifest',return_value=['README.md']),patch.object(rc.subprocess,'check_output',side_effect=[COMMIT+'\n',b'README.md\0',b'abc blob 8\nmodified\n']),patch.object(rc.subprocess,'run',return_value=subprocess.CompletedProcess([],0)),self.assertRaisesRegex(ValueError,'raw commit'):
                rc.inventory(COMMIT,root)
            with patch.object(rc.subprocess,'check_output',return_value=COMMIT+'\n'),patch.object(rc.subprocess,'run',return_value=subprocess.CompletedProcess([],1)),self.assertRaisesRegex(ValueError,'checkout changed'):
                rc.inventory(COMMIT,root)
            with patch.object(rc,'manifest',return_value=['README.md']),patch.object(rc.subprocess,'check_output',side_effect=[COMMIT+'\n',b'README.md\0private\0']),patch.object(rc.subprocess,'run',return_value=subprocess.CompletedProcess([],0)),self.assertRaisesRegex(ValueError,'allowlist'):
                rc.inventory(COMMIT,root)
