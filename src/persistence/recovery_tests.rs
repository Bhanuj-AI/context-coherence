use super::{driver::Inject, recovery::*, sqlite::SqliteFoundation};
use crate::*;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
static NEXT: AtomicU64 = AtomicU64::new(1);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "co2-recover-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn db(&self) -> PathBuf {
        self.0.join("store.db")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn create(t: &Temp) -> Coherence {
    Coherence::create_durable(
        t.db(),
        LifecycleConfig {
            retention: Some(Default::default()),
            ..Default::default()
        },
    )
    .unwrap()
}
fn register(c: &Coherence) {
    c.register_resource("r".into(), "1".into()).unwrap();
}
fn publish(c: &Coherence, a: &str, comp: &str, out: &str) {
    c.begin_with_execution(
        a.into(),
        comp.into(),
        &["r".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.complete(&a.into(), out.into(), vec![0, 255]).unwrap();
}
#[test]
fn recovery_requires_all_sources_and_reconfirms_every_boot() {
    let t = Temp::new();
    let c = create(&t);
    register(&c);
    c.register_resource("s".into(), "1".into()).unwrap();
    publish(&c, "a", "c", "out");
    let before = c.authority_status().unwrap();
    let context_attempt = "pending".into();
    c.begin(context_attempt, "other".into(), &["r".into()], &[])
        .unwrap();
    let ctx = c.context(&"pending".into()).unwrap();
    c.close().unwrap();
    assert_eq!(ctx.resource(&"r".into()), Err(Error::AuthorityClosed));
    let r = Coherence::open_durable(t.db()).unwrap();
    let status = r.authority_status().unwrap();
    assert_eq!(status.namespace, before.namespace);
    assert_eq!(status.boot, Some(2));
    assert_eq!(status.readiness, AuthorityReadiness::RecoveryRequired);
    assert!(
        r.historical_artifact(&"out".into())
            .unwrap()
            .record
            .is_some()
    );
    assert_eq!(r.plan(), Err(Error::RecoveryRequired));
    assert_eq!(r.record(&"out".into()), Err(Error::RecoveryRequired));
    assert_eq!(
        r.new_identity(IdentityKind::Attempt),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        r.register_resource("third".into(), "1".into()),
        Err(Error::RecoveryRequired)
    );
    assert_eq!(
        r.reconcile_source("\0co2-control:fake".into(), "1".into()),
        Err(Error::InvalidReconciliation)
    );
    assert_eq!(
        r.historical_attempt(&"pending".into()).unwrap().state,
        HistoricalAttemptState::Abandoned
    );
    assert_eq!(
        r.reconcile_source("r".into(), "1".into())
            .unwrap()
            .generation,
        2
    );
    assert_eq!(r.plan(), Err(Error::RecoveryRequired));
    r.close().unwrap();
    let r = Coherence::open_durable(t.db()).unwrap();
    assert_eq!(r.authority_status().unwrap().pending_sources.len(), 2);
    assert_eq!(
        r.reconcile_source("r".into(), "1".into())
            .unwrap()
            .generation,
        3
    );
    r.reconcile_source("s".into(), "1".into()).unwrap();
    assert_eq!(r.plan().unwrap().steps[0].action, PlanAction::Recompute);
    r.close().unwrap();
    r.close().unwrap();
}
#[test]
fn ownership_same_process_aliases_and_held_references() {
    use std::os::unix::fs::symlink;
    let t = Temp::new();
    let c = Arc::new(create(&t));
    assert!(matches!(
        Coherence::open_durable(t.db()),
        Err(Error::StoreInUse)
    ));
    symlink(&t.0, t.0.join("alias")).unwrap();
    assert!(matches!(
        Coherence::open_durable(t.0.join("alias/store.db")),
        Err(Error::StoreInUse)
    ));
    symlink(t.db(), t.0.join("link.db")).unwrap();
    assert!(Coherence::open_durable(t.0.join("link.db")).is_err());
    let held = c.clone();
    c.close().unwrap();
    let reopened = Coherence::open_durable(t.db()).unwrap();
    assert_eq!(held.plan(), Err(Error::AuthorityClosed));
    drop(reopened);
}
#[test]
fn hard_links_and_owner_link_rejected_without_reset() {
    let t = Temp::new();
    let c = create(&t);
    c.close().unwrap();
    std::fs::hard_link(t.db(), t.0.join("hard.db")).unwrap();
    assert!(matches!(
        Coherence::open_durable(t.0.join("hard.db")),
        Err(Error::UnsupportedStorage(_))
    ));
    assert!(matches!(
        Coherence::open_durable(t.db()),
        Err(Error::UnsupportedStorage(_))
    ));
    std::fs::remove_file(t.0.join("hard.db")).unwrap();
    Coherence::open_durable(t.db()).unwrap().close().unwrap();
}
#[test]
fn inherited_access_fails_before_locked_mutex() {
    let t = Temp::new();
    let c = Arc::new(create(&t));
    let guard = c.state.lock().unwrap();
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0);
    if pid == 0 {
        let ok = matches!(c.close(), Err(Error::ForkedAuthority));
        unsafe { libc::_exit(if ok { 0 } else { 1 }) }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut status = 0;
    loop {
        let result = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if result == pid {
            break;
        }
        if Instant::now() > deadline {
            unsafe { libc::kill(pid, libc::SIGKILL) };
            panic!("child touched inherited mutex")
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(status, 0);
    drop(guard);
    c.close().unwrap();
}
#[test]
fn durable_id_reservations_burned_and_replay_fenced_after_gc() {
    let t = Temp::new();
    let c = Coherence::create_durable(t.db(), LifecycleConfig::bounded()).unwrap();
    let a = c.new_identity(IdentityKind::Attempt).unwrap();
    let artifact = c.new_identity(IdentityKind::Artifact).unwrap();
    let reserved = c.new_identity(IdentityKind::Execution).unwrap();
    c.begin(a.as_str().into(), "c".into(), &[], &[]).unwrap();
    c.complete(&a.as_str().into(), artifact.as_str().into(), vec![0])
        .unwrap();
    c.collect().unwrap();
    c.close().unwrap();
    for _ in 0..3 {
        let c = Coherence::open_durable(t.db()).unwrap();
        assert!(
            c.discard_identity(IdentityKind::Execution, &reserved)
                .is_err()
        );
        assert!(c.begin(a.as_str().into(), "c".into(), &[], &[]).is_err());
        let next = c.new_identity(IdentityKind::Execution).unwrap();
        assert_ne!(next, reserved);
        c.collect().unwrap();
        c.close().unwrap();
    }
}
#[test]
fn multioutput_dynamic_edges_equal_values_and_captured_generations_rebuild() {
    let t = Temp::new();
    let c = create(&t);
    register(&c);
    for i in 0..2 {
        let a = format!("a{i}");
        c.begin_with_strategy_and_execution(
            a.as_str().into(),
            "producer".into(),
            &["r".into()],
            &[],
            DependencyStrategy::ExplicitStructured,
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete_outputs(
            &a.as_str().into(),
            ["x", "y"]
                .into_iter()
                .map(|n| OutputSubmission {
                    output: n.into(),
                    artifact: format!("{a}/{n}").into(),
                    value: vec![7],
                    declaration: Some(Declaration {
                        source: DeclarationSource::Developer,
                        dependencies: vec![],
                    }),
                })
                .collect(),
        )
        .unwrap();
        if i == 0 {
            c.begin_with_execution(
                "dep".into(),
                "consumer".into(),
                &[],
                &["a0/x".into()],
                ExecutionKind::Deterministic,
            )
            .unwrap();
            c.complete(&"dep".into(), "consumer-out".into(), vec![])
                .unwrap();
        }
    }
    let prior = c.plan().unwrap();
    assert_eq!(
        prior
            .steps
            .iter()
            .find(|s| s.computation.as_str() == "consumer")
            .unwrap()
            .validity,
        ContextValidity::Stale
    );
    c.close().unwrap();
    let c = Coherence::open_durable(t.db()).unwrap();
    c.reconcile_source("r".into(), "1".into()).unwrap();
    assert_eq!(prior, c.plan().unwrap());
    assert!(
        c.historical_artifact(&"a0/x".into())
            .unwrap()
            .record
            .is_some()
    );
    c.collect().unwrap();
    assert!(
        c.historical_artifact(&"a0/x".into())
            .unwrap()
            .record
            .is_some()
    );
}
#[test]
fn exact_max_counters_generations_survive_and_refuse_wrap() {
    let t = Temp::new();
    let c = create(&t);
    register(&c);
    c.mutate(|s| {
        s.lifecycle.issued = [u64::MAX; 3];
        s.resources.get_mut(&"r".into()).unwrap().generation = u64::MAX;
        use crate::engine::DependencyEngine;
        s.engine.resource_changed(&"r".into(), u64::MAX);
        Ok(())
    })
    .unwrap();
    c.close().unwrap();
    let c = Coherence::open_durable(t.db()).unwrap();
    assert_eq!(
        c.reconcile_source("r".into(), "1".into()),
        Err(Error::GenerationExhausted)
    );
    let s = c.lock_admin().unwrap();
    assert_eq!(s.lifecycle.issued, [u64::MAX; 3]);
    assert_eq!(s.resources[&ResourceId::from("r")].generation, u64::MAX);
    assert_eq!(s.recovery.sources.len(), 1);
}
#[test]
fn collected_history_remains_ambiguous_and_fenced() {
    let t = Temp::new();
    let c = create(&t);
    register(&c);
    publish(&c, "a", "c", "old");
    publish(&c, "b", "c", "new");
    c.collect().unwrap();
    let h = c.historical_artifact(&"old".into()).unwrap();
    assert!(h.record.is_none() && h.identity_fenced);
    c.close().unwrap();
    let c = Coherence::open_durable(t.db()).unwrap();
    let h = c.historical_artifact(&"old".into()).unwrap();
    assert!(h.record.is_none() && h.identity_fenced);
    assert_eq!(
        c.historical_attempt(&"a".into()).unwrap().state,
        HistoricalAttemptState::UnknownOrCollected
    );
}
#[test]
fn fault_close_open_retains_committed_unacknowledged_publication() {
    let t = Temp::new();
    let c = create(&t);
    register(&c);
    c.begin("a".into(), "c".into(), &["r".into()], &[]).unwrap();
    c.state.lock().unwrap().durable.as_mut().unwrap().inject = Inject::AmbiguousAfterCommit;
    assert_eq!(
        c.complete(&"a".into(), "out".into(), vec![7]),
        Err(Error::AuthorityFaulted)
    );
    assert_eq!(
        c.authority_status().unwrap().readiness,
        AuthorityReadiness::Faulted
    );
    c.close().unwrap();
    let c = Coherence::open_durable(t.db()).unwrap();
    assert!(
        c.historical_artifact(&"out".into())
            .unwrap()
            .record
            .is_some()
    );
    assert_eq!(
        c.historical_attempt(&"a".into()).unwrap().state,
        HistoricalAttemptState::Completed
    );
}
#[test]
fn corrupt_empty_incompatible_and_old_memory_images_are_not_reset() {
    let t = Temp::new();
    std::fs::write(t.db(), []).unwrap();
    assert!(Coherence::open_durable(t.db()).is_err());
    assert_eq!(std::fs::metadata(t.db()).unwrap().len(), 0);
    assert!(Coherence::create_durable(t.db(), Default::default()).is_err());
    let t = Temp::new();
    let c = create(&t);
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute("PRAGMA user_version=99", [])
        .unwrap();
    c.close().unwrap();
    assert!(Coherence::open_durable(t.db()).is_err());
    let t = Temp::new();
    let memory = Coherence::new();
    let image = super::tests::capture(&memory);
    assert_ne!(image.identity.captured_memory_scope, 0);
    drop(SqliteFoundation::create(&t.db(), &image).unwrap());
    assert!(matches!(
        Coherence::open_durable(t.db()),
        Err(Error::UnsupportedStorage(_))
    ));
    assert_eq!(
        SqliteFoundation::open(&t.db()).unwrap().read().unwrap(),
        image
    );
}
#[test]
fn legacy_record_codec_upgrades_only_inside_recovery_commit() {
    let t = Temp::new();
    let c = create(&t);
    register(&c);
    c.state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .execute("UPDATE foundation_meta SET record_codec=1", [])
        .unwrap();
    c.close().unwrap();
    let c = Coherence::open_durable(t.db()).unwrap();
    let s = c.state.lock().unwrap();
    let version: i64 = s
        .durable
        .as_ref()
        .unwrap()
        .sqlite
        .raw()
        .query_row("SELECT record_codec FROM foundation_meta", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 2);
}
#[test]
fn native_full_error_and_explicit_compaction_failure() {
    let t = Temp::new();
    let c = create(&t);
    register(&c);
    c.begin("a".into(), "c".into(), &[], &[]).unwrap();
    {
        let s = c.state.lock().unwrap();
        let db = s.durable.as_ref().unwrap().sqlite.raw();
        let pages: i64 = db.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
        db.pragma_update(None, "max_page_count", pages).unwrap();
    }
    assert_eq!(
        c.complete(&"a".into(), "large".into(), vec![8; 1024 * 1024]),
        Err(Error::StorageCapacity)
    );
    assert!(c.plan().is_ok());
    c.close().unwrap();
    let c = Coherence::open_durable(t.db()).unwrap();
    c.reconcile_source("r".into(), "1".into()).unwrap();
    let before = c.storage_statistics().unwrap();
    let after = c.compact().unwrap();
    assert_eq!(before.logical_image_bytes, after.logical_image_bytes);
    unsafe extern "C" fn deny_attach(
        _: *mut std::ffi::c_void,
        action: i32,
        _: *const std::ffi::c_char,
        _: *const std::ffi::c_char,
        _: *const std::ffi::c_char,
        _: *const std::ffi::c_char,
    ) -> i32 {
        if action == rusqlite::ffi::SQLITE_ATTACH {
            rusqlite::ffi::SQLITE_DENY
        } else {
            rusqlite::ffi::SQLITE_OK
        }
    }
    {
        let s = c.state.lock().unwrap();
        unsafe {
            rusqlite::ffi::sqlite3_set_authorizer(
                s.durable.as_ref().unwrap().sqlite.raw().handle(),
                Some(deny_attach),
                std::ptr::null_mut(),
            )
        };
    }
    assert_eq!(c.compact(), Err(Error::AuthorityFaulted));
    c.close().unwrap();
    Coherence::open_durable(t.db()).unwrap();
}
#[test]
#[ignore = "recovery subprocess worker"]
fn recovery_worker() {
    let db = PathBuf::from(std::env::var("CO2_RECOVERY_DB").unwrap());
    let mode = std::env::var("CO2_RECOVERY_MODE").unwrap();
    if mode == "owner" {
        let _c = Coherence::create_durable(&db, Default::default()).unwrap();
        std::fs::write(std::env::var("CO2_PRIVATE_CRASH_MARKER").unwrap(), b"owner").unwrap();
        loop {
            thread::park();
        }
    } else {
        let _c = Coherence::open_durable(&db).unwrap();
    }
}
fn worker(t: &Temp, mode: &str, point: Option<&str>) -> (std::process::Child, PathBuf) {
    let marker = t.0.join("marker");
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--ignored",
        "--exact",
        "persistence::recovery_tests::recovery_worker",
    ])
    .env("CO2_RECOVERY_DB", t.db())
    .env("CO2_RECOVERY_MODE", mode)
    .env("CO2_PRIVATE_CRASH_MARKER", &marker)
    .stdout(std::process::Stdio::null());
    if let Some(point) = point {
        cmd.env("CO2_PRIVATE_CRASH_POINT", point);
    }
    let mut child = cmd.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(Instant::now() < deadline);
        assert!(child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(10));
    }
    (child, marker)
}
#[test]
fn competing_process_and_sigkill_release_ownership() {
    let t = Temp::new();
    let (mut child, _) = worker(&t, "owner", None);
    assert!(matches!(
        Coherence::open_durable(t.db()),
        Err(Error::StoreInUse)
    ));
    child.kill().unwrap();
    child.wait().unwrap();
    Coherence::open_durable(t.db()).unwrap();
}
#[test]
fn recovery_sigkill_before_and_after_commit_is_repeatable() {
    for point in ["recovery_before_commit", "recovery_after_commit"] {
        let t = Temp::new();
        let c = create(&t);
        register(&c);
        c.begin("pending".into(), "c".into(), &[], &[]).unwrap();
        let ns = c.authority_status().unwrap().namespace;
        c.close().unwrap();
        let (mut child, _) = worker(&t, "recover", Some(point));
        child.kill().unwrap();
        child.wait().unwrap();
        let db = SqliteFoundation::open(&t.db()).unwrap();
        let i = db.read().unwrap();
        assert_eq!(
            i.identity.boot,
            if point == "recovery_before_commit" {
                1
            } else {
                2
            }
        );
        drop(db);
        let c = Coherence::open_durable(t.db()).unwrap();
        assert_eq!(c.authority_status().unwrap().namespace, ns);
        assert_eq!(
            c.authority_status().unwrap().boot,
            Some(if point == "recovery_before_commit" {
                2
            } else {
                3
            })
        );
        assert_eq!(
            c.historical_attempt(&"pending".into()).unwrap().state,
            HistoricalAttemptState::Abandoned
        );
    }
}

#[test]
fn fork_child_does_not_retain_parent_ownership_after_close() {
    let t = Temp::new();
    let c = create(&t);
    let mut pipe = [0; 2];
    assert_eq!(unsafe { libc::pipe(pipe.as_mut_ptr()) }, 0);
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0);
    if pid == 0 {
        unsafe {
            libc::close(pipe[1]);
            let mut b = 0u8;
            libc::read(pipe[0], (&mut b as *mut u8).cast(), 1);
            libc::_exit(0)
        }
    }
    unsafe {
        libc::close(pipe[0]);
    }
    c.close().unwrap();
    let reopened = Coherence::open_durable(t.db()).unwrap();
    unsafe {
        libc::write(pipe[1], b"x".as_ptr().cast(), 1);
        libc::close(pipe[1]);
        let mut status = 0;
        libc::waitpid(pid, &mut status, 0);
    }
    assert!(matches!(
        Coherence::open_durable(t.db()),
        Err(Error::StoreInUse)
    ));
    reopened.close().unwrap();
}
#[test]
fn maximum_record_and_slot_generations_reconstruct_without_narrowing() {
    let t = Temp::new();
    let m = Coherence::new();
    register(&m);
    publish(&m, "a", "c", "out");
    let mut image = super::tests::capture(&m);
    image.identity.captured_memory_scope = 0;
    image.lifecycle.issued = [u64::MAX; 3];
    image.resources.get_mut(&"r".into()).unwrap().generation = u64::MAX;
    image.computations.get_mut(&"c".into()).unwrap().generation = u64::MAX;
    image
        .slots
        .get_mut(&(ComputationId::from("c"), OutputId::default()))
        .unwrap()
        .generation = u64::MAX;
    image
        .lifecycle
        .record_generations
        .insert("out".into(), u64::MAX);
    let rec = image.records.get_mut(&"out".into()).unwrap();
    let rec = std::sync::Arc::make_mut(rec);
    if let Dependency::Resource(o) = &mut rec.invocation.dependencies[0] {
        o.generation = u64::MAX
    }
    if let Dependency::Resource(o) = &mut rec.provenance.effective[0] {
        o.generation = u64::MAX
    }
    drop(SqliteFoundation::create(&t.db(), &image).unwrap());
    let c = Coherence::open_durable(t.db()).unwrap();
    let state = c.lock_admin().unwrap();
    assert_eq!(
        state.slot_generations[&(ComputationId::from("c"), OutputId::default())],
        u64::MAX
    );
    assert_eq!(
        state.lifecycle.record_generations[&ArtifactId::from("out")],
        u64::MAX
    );
    use crate::engine::DependencyEngine;
    assert!(
        state
            .engine
            .is_valid(&state.engine_keys[&(ComputationId::from("c"), OutputId::default())])
    );
}
#[test]
fn poisoned_authority_can_close_and_recover_safely() {
    let t = Temp::new();
    let c = Arc::new(create(&t));
    let child = c.clone();
    let _ = thread::spawn(move || {
        let _guard = child.state.lock().unwrap();
        panic!("deliberate mutex poison")
    })
    .join();
    assert_eq!(c.plan(), Err(Error::LockPoisoned));
    c.close().unwrap();
    Coherence::open_durable(t.db()).unwrap().close().unwrap();
}
#[test]
fn unsupported_parent_permissions_and_reserved_names_reject_before_sqlite() {
    use std::os::unix::fs::PermissionsExt;
    let t = Temp::new();
    std::fs::set_permissions(&t.0, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(matches!(
        Coherence::create_durable(t.db(), Default::default()),
        Err(Error::UnsupportedStorage(_))
    ));
    assert!(!t.db().exists());
    std::fs::set_permissions(&t.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    for name in ["x.db-wal", "x.db-shm", "x.db-journal", ".x.db.co2-owner"] {
        assert!(matches!(
            Coherence::create_durable(t.0.join(name), Default::default()),
            Err(Error::UnsupportedStorage(_))
        ));
    }
}
#[test]
#[ignore = "publication subprocess worker"]
fn publication_worker() {
    let path = PathBuf::from(std::env::var("CO2_RECOVERY_DB").unwrap());
    let c = Coherence::create_durable(&path, Default::default()).unwrap();
    c.state
        .lock()
        .unwrap()
        .durable
        .as_mut()
        .unwrap()
        .sqlite
        .pause_enabled = false;
    register(&c);
    c.begin_with_execution(
        "a".into(),
        "c".into(),
        &["r".into()],
        &[],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    c.state
        .lock()
        .unwrap()
        .durable
        .as_mut()
        .unwrap()
        .sqlite
        .pause_enabled = true;
    c.complete(&"a".into(), "out".into(), vec![0, 255]).unwrap();
}
#[test]
fn actual_publication_kill_reopens_committed_or_abandoned_attempt() {
    for point in ["before_commit", "after_commit"] {
        let t = Temp::new();
        let marker = t.0.join("marker");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "persistence::recovery_tests::publication_worker",
            ])
            .env("CO2_RECOVERY_DB", t.db())
            .env("CO2_PRIVATE_CRASH_MARKER", &marker)
            .env("CO2_PRIVATE_CRASH_POINT", point)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !marker.exists() {
            assert!(Instant::now() < deadline);
            assert!(child.try_wait().unwrap().is_none());
            thread::sleep(Duration::from_millis(10));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        let c = Coherence::open_durable(t.db()).unwrap();
        assert_eq!(
            c.historical_artifact(&"out".into())
                .unwrap()
                .record
                .is_some(),
            point == "after_commit"
        );
        assert_eq!(
            c.historical_attempt(&"a".into()).unwrap().state,
            if point == "after_commit" {
                HistoricalAttemptState::Completed
            } else {
                HistoricalAttemptState::Abandoned
            }
        );
    }
}

#[test]
fn deep_snapshot_recovery_and_collection_use_stack_safe_engine_queries() {
    // Seed through the existing private codec fixture, avoiding thousands of
    // synchronous commits. Recovery, reconciliation and publication are real.
    let c = Coherence::new();
    register(&c);
    let mut previous = None;
    for i in 0..1800 {
        let a = format!("seed/{i}");
        let name = format!("c/{i:06}");
        let resources = if i == 0 { vec!["r".into()] } else { vec![] };
        c.begin_with_execution(
            a.as_str().into(),
            name.into(),
            &resources,
            previous.as_slice(),
            ExecutionKind::Deterministic,
        )
        .unwrap();
        previous = Some(
            c.complete(&a.as_str().into(), a.into(), vec![0])
                .unwrap()
                .artifact
                .id,
        );
    }
    let mut image = super::model::DomainImage::capture(
        &c.lock().unwrap(),
        super::model::IdentityContext {
            namespace: [19; 16],
            boot: 1,
            revision: 0,
            captured_memory_scope: 0,
        },
    )
    .unwrap();
    // Build a synthetic durable-domain fixture, not a supported memory import.
    // No managed IDs or native capabilities are transplanted. Keep the real
    // recovery rejection of memory-origin images unchanged.
    assert_ne!(image.identity.captured_memory_scope, 0);
    image.identity.captured_memory_scope = 0;
    let t = Temp::new();
    drop(SqliteFoundation::create(&t.db(), &image).unwrap());
    let recovered = Coherence::open_durable(t.db()).unwrap();
    recovered.reconcile_source("r".into(), "1".into()).unwrap();
    assert!(matches!(
        recovered
            .artifact_status(previous.as_ref().unwrap())
            .unwrap(),
        ArtifactStatus::Current(ContextValidity::Stale)
    ));
    assert!(
        recovered
            .plan_actions()
            .unwrap()
            .steps
            .iter()
            .all(|s| s.action == PlanAction::Recompute)
    );
    recovered.collect().unwrap();
    assert_eq!(
        recovered
            .explain_artifact(&previous.unwrap())
            .unwrap()
            .causes[0]
            .path
            .len(),
        1800
    );
    recovered.close().unwrap();
}
