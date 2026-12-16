//! Bounded native fault campaign. All workloads and corruption are synthetic.
use super::*;
use sha2::{Digest, Sha256};
use std::time::Instant;
struct Worker(std::process::Child);
impl std::ops::Deref for Worker {
    type Target = std::process::Child;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for Worker {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
const OPERATIONS: &[&str] = &[
    "capture",
    "single",
    "multi",
    "reconcile",
    "resource",
    "mandatory",
    "collect",
    "reserve",
    "discard",
    "abandon",
];
fn pause(c: &Coherence, enabled: bool) {
    c.state
        .lock()
        .unwrap()
        .durable
        .as_mut()
        .unwrap()
        .sqlite
        .pause_enabled = enabled;
}
fn core_error(e: EquivalenceError) -> Error {
    match e {
        EquivalenceError::Core(e) => e,
        _ => panic!("unexpected {e:?}"),
    }
}
fn capture(c: &Coherence, outputs: &[&str]) -> Result<(), Error> {
    c.begin_contracted(
        "target".into(),
        "target".into(),
        &["code".into()],
        &["A2".into()],
        DependencyStrategy::InvocationLevel,
        ExecutionKind::Deterministic,
        &outputs
            .iter()
            .map(|n| TrustedOutputContract {
                output: (*n).into(),
                artifact_inputs: vec![("A2".into(), DependencySemantics::ExactBytes)],
                mandatory_controls: vec!["code".into()],
            })
            .collect::<Vec<_>>(),
    )
    .map(|_| ())
    .map_err(core_error)
}
fn fixture(c: &Coherence, op: &str) -> String {
    setup(c);
    source(c, 2, b"same");
    match op {
        "single" | "full" => capture(c, &["default"]).unwrap(),
        "multi" => capture(c, &["x", "y"]).unwrap(),
        "abandon" | "recovery" => capture(c, &["default"]).unwrap(),
        "collect" => {
            c.reconcile_reuse(&"B1".into()).unwrap();
            source(c, 3, b"same");
            c.reconcile_reuse(&"B1".into()).unwrap();
        }
        "discard" => return c.new_identity(IdentityKind::Artifact).unwrap(),
        _ => (),
    }
    if op == "recovery" {
        c.new_identities(&[
            IdentityKind::Attempt,
            IdentityKind::Artifact,
            IdentityKind::Execution,
        ])
        .unwrap();
    }
    String::new()
}
fn perform(c: &Coherence, op: &str, token: &str) -> Result<(), Error> {
    match op {
        "capture" => capture(c, &["default"]),
        "single" => c
            .complete(&"target".into(), "target-out".into(), b"value".to_vec())
            .map(|_| ()),
        "multi" => c
            .complete_outputs(
                &"target".into(),
                ["x", "y"]
                    .into_iter()
                    .map(|n| OutputSubmission {
                        output: n.into(),
                        artifact: format!("target-{n}").into(),
                        value: vec![1, 0, 255],
                        declaration: None,
                    })
                    .collect(),
            )
            .map(|_| ()),
        "reconcile" => c
            .reconcile_reuse(&"B1".into())
            .map(|_| ())
            .map_err(|e| match e {
                EquivalenceError::Core(e) => e,
                _ => panic!("unexpected {e:?}"),
            }),
        "resource" => c.register_resource("data".into(), "2".into()).map(|_| ()),
        "mandatory" => c
            .register_mandatory_resource("code".into(), "2".into())
            .map(|_| ())
            .map_err(core_error),
        "collect" => c.collect().map(|_| ()),
        "reserve" => c
            .new_identities(&[
                IdentityKind::Attempt,
                IdentityKind::Artifact,
                IdentityKind::Execution,
            ])
            .map(|_| ()),
        "discard" => c.discard_identity(IdentityKind::Artifact, token),
        "abandon" => c.abandon(&"target".into()),
        "ack" => c.acknowledge_durable_equivalence_recovery(),
        _ => panic!("unknown operation {op}"),
    }
}
fn expected(c: &Coherence, op: &str, token: &str, before: &DomainImage) -> DomainImage {
    if op == "ack" {
        return before.clone();
    }
    let (s, _) = c.state.lock().unwrap().fork_measured().unwrap();
    let candidate = Coherence::from_state(s, false);
    perform(&candidate, op, token).unwrap();
    let mut after =
        DomainImage::capture(&candidate.state.lock().unwrap(), before.identity.clone()).unwrap();
    assert_ne!(&after, before, "target must persist a domain change: {op}");
    after.identity.revision += 1;
    after.validate().unwrap();
    after
}
fn expected_recovery(before: &DomainImage) -> DomainImage {
    let mut after = before.clone();
    after.identity.boot += 1;
    after.identity.revision += 1;
    after.lifecycle.outstanding.clear();
    for a in after.attempts.values_mut() {
        if matches!(a, AttemptImage::Pending(_)) {
            *a = AttemptImage::Abandoned;
        }
    }
    after.equivalence.as_mut().unwrap().pending.clear();
    after
}
fn save_image(path: &std::path::Path, i: &DomainImage) {
    std::fs::write(path, codec::encode(i).unwrap()).unwrap();
}
fn load_image(path: &std::path::Path) -> DomainImage {
    codec::decode(&std::fs::read(path).unwrap()).unwrap()
}
fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn record(name: &str, json: &str, states: &[(&str, &DomainImage)]) {
    if let Ok(dir) = std::env::var("CO2_EQ_QUAL_EVIDENCE") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.json"));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut f| {
                use std::io::Write;
                f.write_all(json.as_bytes())
            })
            .unwrap();
        for (suffix, i) in states {
            save_image(&dir.join(format!("{name}-{suffix}.bin")), i);
        }
    }
}
fn acknowledge(c: &Coherence) {
    for r in c.authority_status().unwrap().pending_sources {
        c.reconcile_source(r, "confirmed".into()).unwrap();
    }
    for p in c.authority_status().unwrap().pending_providers {
        c.revoke_provider(&p).unwrap();
    }
    c.acknowledge_durable_equivalence_recovery().unwrap();
}
#[test]
#[ignore = "isolated qualification worker, invoked by the SIGKILL parent"]
fn crash_worker() {
    let path = PathBuf::from(std::env::var("CO2_EQ_QUAL_DB").unwrap());
    let op = std::env::var("CO2_EQ_QUAL_OPERATION").unwrap();
    let dir = path.parent().unwrap();
    let c = Coherence::create_durable_with_dependency_equivalence(
        &path,
        config(),
        EquivalenceLimits::default(),
    )
    .unwrap();
    pause(&c, false);
    let token = if op == "ack" {
        c.begin_with_execution(
            "constant".into(),
            "constant".into(),
            &[],
            &[],
            ExecutionKind::Deterministic,
        )
        .unwrap();
        c.complete(&"constant".into(), "constant".into(), vec![42])
            .unwrap();
        String::new()
    } else {
        fixture(&c, &op)
    };
    if op == "recovery" {
        let before = image(&c);
        save_image(&dir.join("before.bin"), &before);
        save_image(&dir.join("expected.bin"), &expected_recovery(&before));
        drop(c);
        let _ = Coherence::open_durable_with_dependency_equivalence(&path).unwrap();
    } else {
        let c = if op == "ack" {
            drop(c);
            Coherence::open_durable_with_dependency_equivalence(&path).unwrap()
        } else {
            c
        };
        pause(&c, false);
        let before = image(&c);
        save_image(&dir.join("before.bin"), &before);
        save_image(
            &dir.join("expected.bin"),
            &expected(&c, &op, &token, &before),
        );
        pause(&c, true);
        perform(&c, &op, &token).unwrap();
    }
    panic!("target pause not reached: {op}");
}
#[test]
fn process_kill_matrix_preserves_complete_committed_images() {
    use std::os::unix::process::ExitStatusExt;
    let repeats = std::env::var("CO2_EQ_QUAL_REPEATS")
        .ok()
        .map(|v| v.parse::<usize>().unwrap())
        .unwrap_or(1);
    assert!((1..=3).contains(&repeats));
    let mut cases = Vec::new();
    for op in OPERATIONS {
        for point in [
            "during_sections",
            "before_commit",
            "after_commit",
            "before_install",
            "after_install",
        ] {
            cases.push((*op, point));
        }
    }
    for point in [
        "during_recovery_sections",
        "recovery_before_commit",
        "recovery_after_commit",
        "recovery_before_install",
        "recovery_after_install",
    ] {
        cases.push(("recovery", point));
    }
    for point in ["before_install", "after_install"] {
        cases.push(("ack", point));
    }
    for repeat in 1..=repeats {
        for (op, point) in &cases {
            let t = Temp::new();
            let marker = t.0.join("marker");
            let exe = std::env::current_exe().unwrap();
            let child = std::process::Command::new(&exe)
                .args([
                    "--ignored",
                    "--exact",
                    "persistence::equivalence_tests::fault_qualification::crash_worker",
                ])
                .env("CO2_EQ_QUAL_DB", t.db())
                .env("CO2_EQ_QUAL_OPERATION", op)
                .env("CO2_PRIVATE_CRASH_POINT", point)
                .env("CO2_PRIVATE_CRASH_MARKER", &marker)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::inherit())
                .spawn()
                .unwrap();
            let mut child = Worker(child);
            let deadline = Instant::now() + std::time::Duration::from_secs(30);
            while std::fs::read_to_string(&marker).ok().as_deref() != Some(*point) {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "worker exited at {op}/{point}"
                );
                if Instant::now() > deadline {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    panic!("marker timeout {op}/{point}");
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(std::fs::read_to_string(&marker).unwrap(), *point);
            child.kill().unwrap();
            let status = child.wait().unwrap();
            assert_eq!(status.signal(), Some(libc::SIGKILL));
            let before = load_image(&t.0.join("before.bin"));
            let expected = load_image(&t.0.join("expected.bin"));
            let sql = SqliteFoundation::open(&t.db()).unwrap();
            let committed = sql.read().unwrap();
            drop(sql);
            let pre = point.ends_with("before_commit") || point.starts_with("during_");
            assert_eq!(
                committed,
                if pre { before.clone() } else { expected },
                "partial state at {op}/{point}"
            );
            let started = Instant::now();
            let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
            let open_ns = started.elapsed().as_nanos();
            assert_eq!(
                c.authority_status().unwrap().readiness,
                AuthorityReadiness::RecoveryRequired
            );
            assert!(matches!(c.plan_actions(), Err(Error::RecoveryRequired)));
            consistent(&c);
            let recovered = image(&c);
            assert_eq!(recovered.identity.boot, committed.identity.boot + 1);
            assert_eq!(recovered.identity.namespace, committed.identity.namespace);
            assert_eq!(recovered.records, committed.records);
            assert_eq!(
                recovered.equivalence.as_ref().unwrap().records,
                committed.equivalence.as_ref().unwrap().records
            );
            assert_eq!(
                recovered.equivalence.as_ref().unwrap().witnesses,
                committed.equivalence.as_ref().unwrap().witnesses
            );
            assert_eq!(
                recovered.equivalence.as_ref().unwrap().heads,
                committed.equivalence.as_ref().unwrap().heads
            );
            assert!(recovered.lifecycle.outstanding.is_empty());
            assert!(recovered.equivalence.as_ref().unwrap().pending.is_empty());
            acknowledge(&c);
            consistent(&c);
            let ready_ns = started.elapsed().as_nanos();
            let json = format!(
                "{{\"operation\":\"{op}\",\"point\":\"{point}\",\"repeat\":{repeat},\"evidence\":\"real SIGKILL\",\"signal\":9,\"old_or_new\":\"{}\",\"recovery_open_ns\":{open_ns},\"recovery_ready_ns\":{ready_ns},\"committed_sha256\":\"{}\",\"committed_image_bytes\":{},\"database_bytes\":{},\"retained_records\":{},\"retained_witnesses\":{}}}\n",
                if pre { "old" } else { "new" },
                hash(&codec::encode(&committed).unwrap()),
                codec::encode(&committed).unwrap().len(),
                std::fs::metadata(t.db()).unwrap().len(),
                committed.records.len(),
                committed.equivalence.as_ref().unwrap().witnesses.len()
            );
            record(
                &format!("kill-{op}-{point}-{repeat}"),
                &json,
                &[
                    ("before", &before),
                    ("committed", &committed),
                    ("recovered", &recovered),
                ],
            );
        }
    }
}
#[test]
fn confirmed_rollback_and_postcommit_faults_cover_each_mutation() {
    for op in OPERATIONS {
        for failure in ["rollback", "ambiguous", "installation"] {
            let t = Temp::new();
            let c = fresh(&t);
            let token = fixture(&c, op);
            let before = image(&c);
            let target = expected(&c, op, &token, &before);
            match failure {
                "rollback" => reject(&c),
                "ambiguous" => {
                    c.state.lock().unwrap().durable.as_mut().unwrap().inject =
                        driver::Inject::AmbiguousAfterCommit
                }
                "installation" => {
                    c.state.lock().unwrap().durable.as_mut().unwrap().inject =
                        driver::Inject::Materialization
                }
                _ => unreachable!(),
            }
            let started = Instant::now();
            assert_eq!(
                perform(&c, op, &token),
                Err(if failure == "rollback" {
                    Error::StorageRolledBack
                } else {
                    Error::AuthorityFaulted
                })
            );
            let mutation_ns = started.elapsed().as_nanos();
            assert_eq!(
                image(&c),
                if failure == "rollback" {
                    before.clone()
                } else {
                    target.clone()
                }
            );
            if failure == "rollback" {
                allow(&c);
                consistent(&c);
                perform(&c, op, &token).unwrap();
                assert_eq!(image(&c), target);
            } else {
                assert!(matches!(c.plan_actions(), Err(Error::AuthorityFaulted)));
                assert_eq!(
                    c.state.lock().unwrap().durable.as_ref().unwrap().image,
                    before
                );
            }
            drop(c);
            let started = Instant::now();
            let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
            let open_ns = started.elapsed().as_nanos();
            consistent(&c);
            assert_eq!(image(&c).records, target.records);
            acknowledge(&c);
            consistent(&c);
            record(
                &format!("fault-{op}-{failure}"),
                &format!(
                    "{{\"operation\":\"{op}\",\"fault\":\"{failure}\",\"evidence\":\"injected\",\"mutation_ns\":{mutation_ns},\"recovery_open_ns\":{open_ns}}}\n"
                ),
                &[],
            );
        }
    }
}
#[test]
fn sqlite_page_limit_returns_capacity_without_publication() {
    let t = Temp::new();
    let c = fresh(&t);
    fixture(&c, "full");
    let before = image(&c);
    {
        let s = c.state.lock().unwrap();
        let sql = s.durable.as_ref().unwrap().sqlite.raw();
        let pages: i64 = sql
            .query_row("PRAGMA page_count", [], |r| r.get(0))
            .unwrap();
        sql.pragma_update(None, "max_page_count", pages).unwrap();
    }
    assert_eq!(
        c.complete(&"target".into(), "large".into(), vec![9; 1024 * 1024]),
        Err(Error::StorageCapacity)
    );
    assert_eq!(image(&c), before);
    consistent(&c);
    {
        let s = c.state.lock().unwrap();
        s.durable
            .as_ref()
            .unwrap()
            .sqlite
            .raw()
            .pragma_update(None, "max_page_count", 1_000_000i64)
            .unwrap();
    }
    c.complete(&"target".into(), "large".into(), vec![1])
        .unwrap();
    consistent(&c);
    record(
        "sqlite-full",
        "{\"fault\":\"SQLite max_page_count SQLITE_FULL\",\"device_exhaustion\":false,\"rollback\":\"confirmed\"}\n",
        &[],
    );
}
fn rewrite_eq(sql: &rusqlite::Connection, image: &DomainImage) {
    let data = codec::encode(&(1u64, image.equivalence.clone().unwrap())).unwrap();
    sql.execute(
        "UPDATE foundation_sections SET payload=?1,digest=?2 WHERE name='equivalence'",
        rusqlite::params![data, Sha256::digest(&data).as_slice()],
    )
    .unwrap();
    sql.execute(
        "UPDATE foundation_meta SET image_digest=?1",
        rusqlite::params![Sha256::digest(codec::encode(image).unwrap()).as_slice()],
    )
    .unwrap();
}
#[test]
fn invalid_persistent_facts_and_record_inventories_fail_closed() {
    let cases = [
        "truncated-db",
        "truncated-section",
        "truncated-records",
        "invalid-enum",
        "checksum",
        "unknown-section",
        "missing-section",
        "record-codec",
        "identity-codec",
        "subcodec",
        "missing-witness",
        "missing-binding",
        "zero-v",
        "future-c",
        "mandatory-history",
        "rewritten-resource",
        "missing-contract",
        "fabricated-witness",
    ];
    for case in cases {
        let t = Temp::new();
        let c = fresh(&t);
        setup(&c);
        source(&c, 2, b"same");
        c.reconcile_reuse(&"B1".into()).unwrap();
        let mut bad = image(&c);
        drop(c);
        if case == "truncated-db" {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(t.db())
                .unwrap();
            f.set_len(std::fs::metadata(t.db()).unwrap().len() / 2)
                .unwrap();
        } else {
            let sql = rusqlite::Connection::open(t.db()).unwrap();
            match case {
                "truncated-section" => {
                    sql.execute(
                        "UPDATE foundation_sections SET payload=x'00' WHERE name='equivalence'",
                        [],
                    )
                    .unwrap();
                }
                "truncated-records" => {
                    let data = vec![255u8];
                    sql.execute(
                        "UPDATE foundation_sections SET payload=?1,digest=?2 WHERE name='records'",
                        rusqlite::params![data, Sha256::digest(&data).as_slice()],
                    )
                    .unwrap();
                }
                "invalid-enum" => {
                    let mut data =
                        codec::encode(&(1u64, bad.equivalence.clone().unwrap())).unwrap();
                    let needle =
                        codec::encode(&(ArtifactId::from("A1"), DependencySemantics::ExactBytes))
                            .unwrap();
                    let position = data
                        .windows(needle.len())
                        .position(|w| w == needle)
                        .unwrap();
                    data[position + needle.len() - 1] = 255;
                    assert!(codec::decode::<(u64, EquivalenceState)>(&data).is_err());
                    sql.execute("UPDATE foundation_sections SET payload=?1,digest=?2 WHERE name='equivalence'",rusqlite::params![data,Sha256::digest(&data).as_slice()]).unwrap();
                }
                "checksum" => {
                    sql.execute("UPDATE foundation_sections SET digest=zeroblob(32) WHERE name='equivalence'",[]).unwrap();
                }
                "unknown-section" => {
                    sql.execute(
                        "INSERT INTO foundation_sections VALUES('unknown',x'00',zeroblob(32))",
                        [],
                    )
                    .unwrap();
                }
                "missing-section" => {
                    sql.execute(
                        "DELETE FROM foundation_sections WHERE name='equivalence'",
                        [],
                    )
                    .unwrap();
                }
                "record-codec" => {
                    sql.execute("UPDATE foundation_meta SET record_codec=99", [])
                        .unwrap();
                }
                "identity-codec" => {
                    sql.execute("UPDATE foundation_meta SET identity_codec=99", [])
                        .unwrap();
                }
                "subcodec" => {
                    let mut data =
                        codec::encode(&(1u64, bad.equivalence.clone().unwrap())).unwrap();
                    data[..8].copy_from_slice(&2u64.to_be_bytes());
                    sql.execute("UPDATE foundation_sections SET payload=?1,digest=?2 WHERE name='equivalence'",rusqlite::params![data,Sha256::digest(&data).as_slice()]).unwrap();
                }
                _ => {
                    let eq = bad.equivalence.as_mut().unwrap();
                    match case {
                        "missing-witness" => eq.witnesses.clear(),
                        "missing-binding" => eq.records.get_mut(&"B1".into()).unwrap().full.clear(),
                        "zero-v" => {
                            eq.heads
                                .get_mut(&("B".into(), OutputId::default()))
                                .unwrap()
                                .value_revision = 0
                        }
                        "future-c" => {
                            eq.records
                                .get_mut(&"B1".into())
                                .unwrap()
                                .coordinates
                                .continuity_epoch = u64::MAX
                        }
                        "mandatory-history" => {
                            eq.records.get_mut(&"B1".into()).unwrap().guards.clear()
                        }
                        "missing-contract" => {
                            eq.records.get_mut(&"B1".into()).unwrap().contract = None
                        }
                        "fabricated-witness" => {
                            let w = eq.witnesses.values_mut().next().unwrap();
                            w.artifact_bindings.clear();
                            w.effective_dependencies.clear();
                        }
                        "rewritten-resource" => {
                            let w = eq.witnesses.values_mut().next().unwrap();
                            for d in &mut w.effective_dependencies {
                                if let Dependency::Resource(o) = d {
                                    o.version = "substitution".into();
                                }
                            }
                        }
                        _ => unreachable!(),
                    }
                    rewrite_eq(&sql, &bad);
                }
            }
        }
        let bytes = std::fs::read(t.db()).unwrap();
        let started = Instant::now();
        assert!(
            Coherence::open_durable_with_dependency_equivalence(t.db()).is_err(),
            "accepted {case}"
        );
        let rejection_ns = started.elapsed().as_nanos();
        assert_eq!(
            std::fs::read(t.db()).unwrap(),
            bytes,
            "rewrote corrupt storage {case}"
        );
        record(
            &format!("corrupt-{case}"),
            &format!(
                "{{\"case\":\"{case}\",\"rejected\":true,\"database_unchanged\":true,\"sha256\":\"{}\",\"rejection_ns\":{rejection_ns}}}\n",
                hash(&bytes)
            ),
            &[],
        );
    }
}

// Inject at SQLite's native main-file I/O interface. This exercises SQLite's real
// error/rollback path but is simulated I/O, not a failing disk or power-loss test.
struct IoState {
    original: *const rusqlite::ffi::sqlite3_io_methods,
    sync: bool,
    armed: bool,
    hit: bool,
}
thread_local! { static IO: std::cell::RefCell<Option<IoState>> = const { std::cell::RefCell::new(None) }; }
unsafe extern "C" fn failing_write(
    file: *mut rusqlite::ffi::sqlite3_file,
    data: *const std::ffi::c_void,
    amount: i32,
    offset: i64,
) -> i32 {
    let (fail, original) = IO.with(|v| {
        let mut s = v.borrow_mut();
        let s = s.as_mut().unwrap();
        let fail = s.armed && !s.sync;
        if fail {
            s.armed = false;
            s.hit = true;
        }
        (fail, s.original)
    });
    if fail {
        rusqlite::ffi::SQLITE_IOERR_WRITE
    } else {
        unsafe { ((*original).xWrite.unwrap())(file, data, amount, offset) }
    }
}
unsafe extern "C" fn failing_sync(file: *mut rusqlite::ffi::sqlite3_file, flags: i32) -> i32 {
    let (fail, original) = IO.with(|v| {
        let mut s = v.borrow_mut();
        let s = s.as_mut().unwrap();
        let fail = s.armed && s.sync;
        if fail {
            s.armed = false;
            s.hit = true;
        }
        (fail, s.original)
    });
    if fail {
        rusqlite::ffi::SQLITE_IOERR_FSYNC
    } else {
        unsafe { ((*original).xSync.unwrap())(file, flags) }
    }
}
struct IoFault<'a> {
    _core: &'a Coherence,
    file: *mut rusqlite::ffi::sqlite3_file,
    original: *const rusqlite::ffi::sqlite3_io_methods,
    _methods: Box<rusqlite::ffi::sqlite3_io_methods>,
}
impl<'a> IoFault<'a> {
    fn install(c: &'a Coherence, sync: bool) -> Self {
        let s = c.state.lock().unwrap();
        let sql = s.durable.as_ref().unwrap().sqlite.raw();
        let mut file = std::ptr::null_mut::<rusqlite::ffi::sqlite3_file>();
        assert_eq!(
            unsafe {
                rusqlite::ffi::sqlite3_file_control(
                    sql.handle(),
                    c"main".as_ptr(),
                    rusqlite::ffi::SQLITE_FCNTL_FILE_POINTER,
                    (&mut file as *mut *mut rusqlite::ffi::sqlite3_file).cast(),
                )
            },
            rusqlite::ffi::SQLITE_OK
        );
        assert!(!file.is_null());
        let original = unsafe { (*file).pMethods };
        assert!(!original.is_null());
        let mut methods = Box::new(unsafe { *original });
        methods.xWrite = Some(failing_write);
        methods.xSync = Some(failing_sync);
        IO.with(|v| {
            assert!(v.borrow().is_none());
            *v.borrow_mut() = Some(IoState {
                original,
                sync,
                armed: true,
                hit: false,
            });
        });
        unsafe { (*file).pMethods = &*methods };
        Self {
            _core: c,
            file,
            original,
            _methods: methods,
        }
    }
    fn hit(&self) -> bool {
        IO.with(|v| v.borrow().as_ref().unwrap().hit)
    }
}
impl Drop for IoFault<'_> {
    fn drop(&mut self) {
        unsafe { (*self.file).pMethods = self.original };
        IO.with(|v| *v.borrow_mut() = None);
    }
}
#[test]
fn native_sqlite_write_and_sync_errors_fault_without_partial_admission() {
    for sync in [false, true] {
        let t = Temp::new();
        let c = fresh(&t);
        fixture(&c, "reconcile");
        let before = image(&c);
        let target = expected(&c, "reconcile", "", &before);
        let io = IoFault::install(&c, sync);
        assert_eq!(perform(&c, "reconcile", ""), Err(Error::AuthorityFaulted));
        assert!(io.hit());
        drop(io);
        assert!(matches!(c.plan_actions(), Err(Error::AuthorityFaulted)));
        drop(c);
        let started = Instant::now();
        let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
        let ns = started.elapsed().as_nanos();
        let recovered = image(&c);
        // A failed commit may leave old or new durable data; never mixed witness/head support.
        let mut contents = recovered.clone();
        contents.identity = before.identity.clone();
        let mut target = target;
        target.identity = before.identity.clone();
        assert!(contents == before || contents == target);
        consistent(&c);
        acknowledge(&c);
        consistent(&c);
        let name = if sync { "fsync" } else { "write" };
        record(
            &format!("io-{name}"),
            &format!(
                "{{\"fault\":\"SQLITE_IOERR_{name}\",\"evidence\":\"injected native SQLite file method\",\"physical_device_failure\":false,\"authority_faulted\":true,\"recovery_open_ns\":{ns}}}\n"
            ),
            &[],
        );
    }
}
#[test]
fn multi_boot_guard_aba_history_and_old_handles_remain_fenced() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    c.register_mandatory_resource("policy".into(), "1".into())
        .unwrap();
    consumer(&c, "d1", "D", "B1", "D1", DependencySemantics::ExactBytes);
    c.begin_with_execution(
        "late".into(),
        "late".into(),
        &[],
        &["B1".into()],
        ExecutionKind::Deterministic,
    )
    .unwrap();
    let ids = c
        .new_identities(&[
            IdentityKind::Attempt,
            IdentityKind::Artifact,
            IdentityKind::Execution,
        ])
        .unwrap();
    let original = image(&c);
    let original_d = c.record(&"D1".into()).unwrap();
    drop(c);
    let mut floors = original.equivalence.as_ref().unwrap().heads.clone();
    for boot in 2..=4 {
        let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
        assert!(matches!(c.plan_actions(), Err(Error::RecoveryRequired)));
        consistent(&c);
        acknowledge(&c);
        assert_eq!(c.authority_status().unwrap().boot, Some(boot));
        assert!(
            c.complete(&"late".into(), "late-result".into(), vec![0])
                .is_err()
        );
        for id in &ids {
            assert_eq!(
                c.discard_identity(id.kind, &id.value),
                Err(Error::InvalidIdentity)
            );
        }
        assert_eq!(
            c.historical_attempt(&"late".into()).unwrap().state,
            if boot == 2 {
                HistoricalAttemptState::Abandoned
            } else {
                HistoricalAttemptState::UnknownOrCollected
            }
        );
        if boot == 2 {
            c.begin_with_execution(
                "a-policy".into(),
                "A".into(),
                &["data".into(), "policy".into()],
                &[],
                ExecutionKind::Deterministic,
            )
            .unwrap();
            c.complete(&"a-policy".into(), "A-policy".into(), b"same".to_vec())
                .unwrap();
        } else if boot == 3 {
            source(&c, 3, b"same");
            consumer(
                &c,
                "b-after",
                "B",
                "A3",
                "B-after",
                DependencySemantics::ArtifactVersion,
            );
            assert!(matches!(
                c.reconcile_reuse(&"D1".into()),
                Err(EquivalenceError::Ineligible(
                    ReuseRejection::MandatoryControlChanged
                        | ReuseRejection::StrictDependencyChanged
                ))
            ));
        }
        c.collect().unwrap();
        consistent(&c);
        let after = image(&c);
        let eq = after.equivalence.as_ref().unwrap();
        for (slot, old) in &floors {
            let n = eq.heads[slot];
            assert!(
                n.artifact_generation >= old.artifact_generation
                    && n.value_revision >= old.value_revision
                    && n.continuity_epoch >= old.continuity_epoch
                    && n.mandatory_guard_revision >= old.mandatory_guard_revision
            );
        }
        floors = eq.heads.clone();
        assert_eq!(c.record(&"D1".into()).unwrap(), original_d);
        assert_eq!(
            eq.records[&ArtifactId::from("D1")],
            original.equivalence.as_ref().unwrap().records[&ArtifactId::from("D1")]
        );
        if boot >= 3 {
            assert!(
                eq.heads[&("A".into(), OutputId::default())].mandatory_guard_revision
                    >= original.equivalence.as_ref().unwrap().heads
                        [&("A".into(), OutputId::default())]
                        .mandatory_guard_revision
                        + 2
            );
        }
        record(
            &format!("boot-{boot}"),
            &format!(
                "{{\"boot\":{boot},\"old_handles_rejected\":true,\"records\":{},\"witnesses\":{}}}\n",
                after.records.len(),
                eq.witnesses.len()
            ),
            &[("committed", &after)],
        );
    }
}
#[test]
fn recovery_does_not_restore_provider_trust_or_execution_permission() {
    let t = Temp::new();
    let c = fresh(&t);
    setup(&c);
    c.enroll_local(
        "trusted".into(),
        "1".into(),
        std::collections::BTreeMap::from([("profile".into(), "1".into())]),
    )
    .unwrap();
    for (name, kind) in [
        ("human", ExecutionKind::HumanDecision),
        ("effect", ExecutionKind::SideEffectingOperation),
        ("funding", ExecutionKind::IrreversibleOperation),
        ("unknown", ExecutionKind::Unknown),
    ] {
        c.begin_with_execution(name.into(), name.into(), &[], &["B1".into()], kind)
            .unwrap();
        c.complete(&name.into(), name.into(), vec![0]).unwrap();
    }
    let before = image(&c);
    drop(c);
    let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
    assert_eq!(
        c.authority_status().unwrap().pending_providers,
        vec!["trusted"]
    );
    assert!(c.acknowledge_durable_equivalence_recovery().is_err());
    for r in c.authority_status().unwrap().pending_sources {
        c.reconcile_source(r, "confirmed".into()).unwrap();
    }
    assert!(c.acknowledge_durable_equivalence_recovery().is_err());
    c.revoke_provider("trusted").unwrap();
    c.acknowledge_durable_equivalence_recovery().unwrap();
    let plan = c.plan_actions().unwrap();
    for (name, action) in [
        ("human", PlanAction::Revalidate),
        ("effect", PlanAction::Block),
        ("funding", PlanAction::Escalate),
        ("unknown", PlanAction::Block),
    ] {
        assert_eq!(
            plan.steps
                .iter()
                .find(|s| s.computation.as_str() == name)
                .unwrap()
                .action,
            action
        );
        assert!(c.reconcile_reuse(&name.into()).is_err());
    }
    assert_eq!(image(&c).records, before.records);
    assert!(!image(&c).providers["trusted"].active);
    consistent(&c);
}

#[test]
fn real_sqlite_commit_rejection_is_faulted_for_all_mutations() {
    for op in OPERATIONS {
        let t = Temp::new();
        let c = fresh(&t);
        let token = fixture(&c, op);
        let before = image(&c);
        c.state.lock().unwrap().durable.as_ref().unwrap().sqlite.raw().execute_batch("CREATE TEMP TABLE qual_parent(id INTEGER PRIMARY KEY); CREATE TEMP TABLE qual_child(id INTEGER REFERENCES qual_parent(id) DEFERRABLE INITIALLY DEFERRED); CREATE TEMP TRIGGER qual_fail_commit AFTER INSERT ON main.foundation_sections BEGIN INSERT INTO qual_child VALUES(999); END;").unwrap();
        assert_eq!(perform(&c, op, &token), Err(Error::AuthorityFaulted));
        assert_eq!(image(&c), before);
        assert!(matches!(c.plan_actions(), Err(Error::AuthorityFaulted)));
        drop(c);
        let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
        consistent(&c);
        assert_eq!(image(&c).records, before.records);
        acknowledge(&c);
        consistent(&c);
        record(
            &format!("commit-error-{op}"),
            &format!(
                "{{\"operation\":\"{op}\",\"evidence\":\"SQLite deferred constraint COMMIT failure\",\"authority_faulted\":true,\"old_domain_state_retained\":true}}\n"
            ),
            &[],
        );
    }
}
#[test]
fn lifecycle_recovery_operational_samples() {
    for trial in 1..=3 {
        let t = Temp::new();
        let c = fresh(&t);
        c.register_resource("data".into(), "1".into()).unwrap();
        c.register_mandatory_resource("code".into(), "1".into())
            .unwrap();
        source(&c, 1, &vec![7; 16 * 1024]);
        consumer(&c, "b1", "B", "A1", "B1", DependencySemantics::ExactBytes);
        for n in 2..=13 {
            source(&c, n, &vec![7; 16 * 1024]);
            c.reconcile_reuse(&"B1".into()).unwrap();
            if n == 3 {
                c.begin_with_execution(
                    "pinned".into(),
                    "pinned".into(),
                    &[],
                    &["B1".into()],
                    ExecutionKind::Deterministic,
                )
                .unwrap();
            }
        }
        let before = image(&c);
        let stats_before = c.storage_statistics().unwrap();
        assert!(c.collect_with_witness_budget(1).is_err());
        assert_eq!(image(&c), before);
        let started = Instant::now();
        c.collect().unwrap();
        let pinned_collection_ns = started.elapsed().as_nanos();
        let pinned = image(&c);
        assert_eq!(pinned.equivalence.as_ref().unwrap().witnesses.len(), 2);
        c.abandon(&"pinned".into()).unwrap();
        let started = Instant::now();
        c.collect_with_witness_budget(1).unwrap();
        let final_collection_ns = started.elapsed().as_nanos();
        let collected = image(&c);
        consistent(&c);
        assert_eq!(collected.equivalence.as_ref().unwrap().witnesses.len(), 1);
        assert_eq!(
            collected.equivalence.as_ref().unwrap().heads,
            before.equivalence.as_ref().unwrap().heads
        );
        let stats_after = c.storage_statistics().unwrap();
        let logical_writes = c
            .state
            .lock()
            .unwrap()
            .durable
            .as_ref()
            .unwrap()
            .logical_bytes;
        drop(c);
        let started = Instant::now();
        let c = Coherence::open_durable_with_dependency_equivalence(t.db()).unwrap();
        let open_ns = started.elapsed().as_nanos();
        consistent(&c);
        assert_eq!(image(&c).records, collected.records);
        acknowledge(&c);
        let ready_ns = started.elapsed().as_nanos();
        consistent(&c);
        let data = format!(
            "{{\"trial\":{trial},\"payload_bytes\":16384,\"equal_replacements\":12,\"before_records\":{},\"pinned_records\":{},\"after_records\":{},\"before_witnesses\":{},\"after_witnesses\":1,\"logical_bytes_before\":{},\"logical_bytes_after\":{},\"database_bytes_before\":{},\"database_bytes_after\":{},\"free_pages_before\":{},\"free_pages_after\":{},\"logical_write_bytes\":{logical_writes},\"pinned_collection_ns\":{pinned_collection_ns},\"final_collection_ns\":{final_collection_ns},\"recovery_open_ns\":{open_ns},\"recovery_ready_ns\":{ready_ns}}}\n",
            before.records.len(),
            pinned.records.len(),
            collected.records.len(),
            before.equivalence.as_ref().unwrap().witnesses.len(),
            stats_before.logical_image_bytes,
            stats_after.logical_image_bytes,
            stats_before.database_bytes,
            stats_after.database_bytes,
            stats_before.free_pages,
            stats_after.free_pages
        );
        record(
            &format!("operational-{trial}"),
            &data,
            &[
                ("before", &before),
                ("pinned", &pinned),
                ("collected", &collected),
            ],
        );
    }
}
