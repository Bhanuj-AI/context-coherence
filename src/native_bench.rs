//! Test-only native measurement harness. No production timing or allocator hooks.
#[cfg(feature = "dependency-equivalence")]
use crate::equivalence::*;
use crate::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

#[allow(dead_code)]
struct Meter;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
#[allow(dead_code)]
fn allocated(n: usize) {
    let live = LIVE.fetch_add(n, Ordering::Relaxed) + n;
    PEAK.fetch_max(live, Ordering::Relaxed);
    ALLOCATED.fetch_add(n, Ordering::Relaxed);
}
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            allocated(l.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            LIVE.fetch_sub(l.size(), Ordering::Relaxed);
            allocated(n);
        }
        q
    }
}
#[cfg(all(
    test,
    feature = "native-bench-instrumentation",
    not(feature = "persistence-sqlite")
))]
#[global_allocator]
static ALLOCATOR: Meter = Meter;
thread_local! {
    static MEASURE_LOCK: Cell<bool> = const { Cell::new(false) };
    static LOCK_NS: Cell<u64> = const { Cell::new(0) };
    static LOCK_CALLS: Cell<u64> = const { Cell::new(0) };
    static HOLD_NS: Cell<u64> = const { Cell::new(0) };
    static STAGES: RefCell<BTreeMap<&'static str, StageCount>> = const { RefCell::new(BTreeMap::new()) };
}
#[cfg(all(test, feature = "native-bench-instrumentation"))]
pub(crate) fn lock_started() -> Option<Instant> {
    MEASURE_LOCK.with(|v| v.get().then(Instant::now))
}
#[cfg(all(test, feature = "native-bench-instrumentation"))]
pub(crate) fn lock_acquired(start: Option<Instant>) {
    if let Some(start) = start {
        LOCK_NS.with(|v| v.set(v.get() + start.elapsed().as_nanos() as u64));
        LOCK_CALLS.with(|v| v.set(v.get() + 1));
    }
}
#[cfg(all(
    test,
    feature = "native-bench-instrumentation",
    not(feature = "persistence-sqlite")
))]
pub(crate) struct HeldGuard<'a> {
    guard: std::sync::MutexGuard<'a, crate::store::State<crate::engine::SalsaEngine>>,
    start: Option<Instant>,
}
#[cfg(all(
    test,
    feature = "native-bench-instrumentation",
    not(feature = "persistence-sqlite")
))]
impl<'a> HeldGuard<'a> {
    pub fn new(
        guard: std::sync::MutexGuard<'a, crate::store::State<crate::engine::SalsaEngine>>,
    ) -> Self {
        Self {
            guard,
            start: MEASURE_LOCK.with(|v| v.get().then(Instant::now)),
        }
    }
}
#[cfg(all(
    test,
    feature = "native-bench-instrumentation",
    not(feature = "persistence-sqlite")
))]
impl std::ops::Deref for HeldGuard<'_> {
    type Target = crate::store::State<crate::engine::SalsaEngine>;
    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}
#[cfg(all(
    test,
    feature = "native-bench-instrumentation",
    not(feature = "persistence-sqlite")
))]
impl std::ops::DerefMut for HeldGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard
    }
}
#[cfg(all(
    test,
    feature = "native-bench-instrumentation",
    not(feature = "persistence-sqlite")
))]
impl Drop for HeldGuard<'_> {
    fn drop(&mut self) {
        if let Some(t) = self.start {
            HOLD_NS.with(|v| v.set(v.get() + t.elapsed().as_nanos() as u64));
        }
    }
}
#[derive(Default, Clone)]
struct StageCount {
    calls: u64,
    ns: u64,
    allocated: u64,
}
#[cfg(all(test, feature = "native-bench-instrumentation"))]
pub(crate) struct Stage {
    name: &'static str,
    start: Option<(Instant, usize)>,
}
#[cfg(all(test, feature = "native-bench-instrumentation"))]
pub(crate) fn stage(name: &'static str) -> Stage {
    Stage {
        name,
        start: MEASURE_LOCK.with(|v| {
            v.get()
                .then(|| (Instant::now(), ALLOCATED.load(Ordering::Relaxed)))
        }),
    }
}
#[cfg(all(test, feature = "native-bench-instrumentation"))]
impl Drop for Stage {
    fn drop(&mut self) {
        if let Some((start, allocated)) = self.start {
            let ns = start.elapsed().as_nanos() as u64;
            let bytes = ALLOCATED.load(Ordering::Relaxed).saturating_sub(allocated) as u64;
            STAGES.with(|v| {
                let mut v = v.borrow_mut();
                let s = v.entry(self.name).or_default();
                s.calls += 1;
                s.ns += ns;
                s.allocated += bytes;
            });
        }
    }
}
#[derive(Default)]
struct Samples {
    latency: Vec<u64>,
    wait: Vec<u64>,
    hold: Vec<u64>,
    stages: BTreeMap<&'static str, StageCount>,
    lock_calls: u64,
    allocations: u64,
}
#[derive(Default)]
struct Metrics {
    ops: BTreeMap<&'static str, Samples>,
    executions: u64,
    avoided: u64,
    publications: u64,
    reconciliations: u64,
}
impl Metrics {
    fn timed<T>(&mut self, name: &'static str, f: impl FnOnce() -> T) -> T {
        if cfg!(all(test, feature = "native-bench-instrumentation")) {
            LOCK_NS.with(|v| v.set(0));
            LOCK_CALLS.with(|v| v.set(0));
            HOLD_NS.with(|v| v.set(0));
            STAGES.with(|v| v.borrow_mut().clear());
        }
        let before = ALLOCATED.load(Ordering::Relaxed);
        if cfg!(all(test, feature = "native-bench-instrumentation")) {
            MEASURE_LOCK.with(|v| v.set(true));
        }
        let start = Instant::now();
        let result = f();
        let ns = start.elapsed().as_nanos() as u64;
        if cfg!(all(test, feature = "native-bench-instrumentation")) {
            MEASURE_LOCK.with(|v| v.set(false));
        }
        let sample = self.ops.entry(name).or_default();
        sample.latency.push(ns);
        sample.wait.push(LOCK_NS.with(Cell::get));
        sample.hold.push(HOLD_NS.with(Cell::get));
        STAGES.with(|v| {
            for (name, s) in &*v.borrow() {
                let target = sample.stages.entry(name).or_default();
                target.calls += s.calls;
                target.ns += s.ns;
                target.allocated += s.allocated;
            }
        });
        sample.lock_calls += LOCK_CALLS.with(Cell::get);
        sample.allocations += ALLOCATED.load(Ordering::Relaxed).saturating_sub(before) as u64;
        result
    }
    fn merge(&mut self, other: Self) {
        self.executions += other.executions;
        self.avoided += other.avoided;
        self.publications += other.publications;
        self.reconciliations += other.reconciliations;
        for (name, s) in other.ops {
            let a = self.ops.entry(name).or_default();
            a.latency.extend(s.latency);
            a.wait.extend(s.wait);
            a.hold.extend(s.hold);
            for (name, s) in s.stages {
                let target = a.stages.entry(name).or_default();
                target.calls += s.calls;
                target.ns += s.ns;
                target.allocated += s.allocated;
            }
            a.lock_calls += s.lock_calls;
            a.allocations += s.allocations;
        }
    }
}
fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .map(|s| s.parse().unwrap())
        .unwrap_or(default)
}
fn summary(values: &[u64]) -> String {
    if values.is_empty() {
        return "null".into();
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let p = |n: usize| sorted[(sorted.len() * n).div_ceil(100).saturating_sub(1)];
    format!(
        "{{\"samples\":{},\"p50_ns\":{},\"p95_ns\":{},\"p99_ns\":{},\"sum_ns\":{},\"max_ns\":{}}}",
        sorted.len(),
        p(50),
        p(95),
        p(99),
        values.iter().map(|v| *v as u128).sum::<u128>(),
        sorted.last().unwrap()
    )
}
fn mode_core(mode: &str, keep: usize, controls: usize) -> Coherence {
    let config = LifecycleConfig {
        retention: Some(RetentionPolicy {
            historical_artifacts: keep,
            terminal_attempts: 0,
        }),
        ..Default::default()
    };
    let c = if mode == "strict" {
        Coherence::with_lifecycle(config)
    } else {
        #[cfg(feature = "dependency-equivalence")]
        {
            Coherence::with_dependency_equivalence(
                config,
                EquivalenceLimits {
                    max_witnesses: 1_000_000,
                    max_guard_entries: 65536,
                },
            )
            .unwrap()
        }
        #[cfg(not(feature = "dependency-equivalence"))]
        {
            panic!("equivalence mode needs its feature")
        }
    };
    for i in 0..controls {
        let id = ResourceId::from(format!("control{i}"));
        if mode == "strict" {
            c.register_resource(id, "1".into()).unwrap();
        } else {
            #[cfg(feature = "dependency-equivalence")]
            c.register_mandatory_resource(id, "1".into()).unwrap();
        }
    }
    c
}
fn compute(parent_values: &[u64], root_value: u64, work: usize) -> u64 {
    let start = Instant::now();
    let mut noise = 17u64;
    if work > 0 {
        while start.elapsed() < Duration::from_micros(work as u64) {
            for _ in 0..64 {
                noise = noise.wrapping_mul(6364136223846793005).wrapping_add(1);
            }
            std::hint::black_box(noise);
        }
    }
    parent_values.iter().fold(root_value, |value, parent| {
        value.wrapping_mul(257).wrapping_add(*parent)
    })
}
#[allow(clippy::too_many_arguments)]
fn publish(
    c: &Coherence,
    mode: &str,
    node: &str,
    serial: u64,
    parents: &[ArtifactId],
    controls: usize,
    payload: usize,
    value: u64,
    m: &mut Metrics,
) -> ArtifactId {
    let attempt = AttemptId::from(format!("{node}-a{serial}"));
    let artifact = ArtifactId::from(format!("{node}-r{serial}"));
    let mut resources = (0..controls)
        .map(|i| ResourceId::from(format!("control{i}")))
        .collect::<Vec<_>>();
    if parents.is_empty() {
        let input = ResourceId::from(format!("source-{node}"));
        m.timed("resource_registration", || {
            c.register_resource(input.clone(), serial.to_string().into())
                .unwrap()
        });
        resources.push(input);
    }
    m.timed("capture", || {
        #[cfg(feature = "dependency-equivalence")]
        if mode == "exact" && !parents.is_empty() {
            c.begin_contracted(
                attempt.clone(),
                node.into(),
                &resources,
                parents,
                DependencyStrategy::InvocationLevel,
                ExecutionKind::Deterministic,
                &[TrustedOutputContract {
                    output: OutputId::default(),
                    artifact_inputs: parents
                        .iter()
                        .cloned()
                        .map(|a| (a, DependencySemantics::ExactBytes))
                        .collect(),
                    mandatory_controls: vec!["control0".into()],
                }],
            )
            .unwrap();
            return;
        }
        let _ = mode;
        c.begin_with_execution(
            attempt.clone(),
            node.into(),
            &resources,
            parents,
            ExecutionKind::Deterministic,
        )
        .unwrap();
    });
    let mut bytes = vec![11; payload.max(8)];
    bytes[..8].copy_from_slice(&value.to_le_bytes());
    m.timed("publication", || {
        c.complete(&attempt, artifact.clone(), bytes).unwrap()
    });
    m.executions += 1;
    m.publications += 1;
    artifact
}
fn reconcile(c: &Coherence, id: &ArtifactId, m: &mut Metrics) -> bool {
    #[cfg(feature = "dependency-equivalence")]
    {
        if std::env::var("CO2_BENCH_DIRECT").is_ok_and(|s| s == "1") {
            let outcome = m.timed("reconciliation", || c.reconcile_reuse(id));
            match outcome {
                Ok(ReconciliationOutcome::Reconciled(_)) => {
                    m.avoided += 1;
                    m.reconciliations += 1;
                    return true;
                }
                Ok(ReconciliationOutcome::Unchanged) => {
                    m.avoided += 1;
                    return true;
                }
                Err(EquivalenceError::Ineligible(_)) => return false,
                Err(e) => panic!("unexpected reconciliation failure: {e}"),
            }
        }
        let assessment = m.timed("assessment", || c.assess_reuse(id).unwrap());
        if assessment.eligibility == ReuseEligibility::ReconciliationEligible {
            m.timed("reconciliation", || c.reconcile_reuse(id).unwrap());
            m.avoided += 1;
            m.reconciliations += 1;
            return true;
        }
    }
    #[cfg(not(feature = "dependency-equivalence"))]
    let _ = (c, id, m);
    false
}
fn graph(n: usize, width: usize, fanin: usize) -> Vec<Vec<usize>> {
    (0..n)
        .map(|i| {
            let level = i / width;
            if level == 0 {
                return vec![];
            }
            let first = (level - 1) * width;
            let end = (first + width).min(n);
            (0..fanin.min(end - first))
                .map(|offset| first + ((i % width + offset) % (end - first)))
                .collect()
        })
        .collect()
}
fn rss() -> u64 {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse::<u64>()
        .unwrap()
        * 1024
}
#[test]
#[ignore = "explicit native benchmark; writes measurements only when configured"]
fn measure() {
    run_workload();
}
pub(crate) fn run_workload() {
    if cfg!(feature = "persistence-sqlite") {
        panic!("native memory benchmark requires a build without persistence-sqlite");
    }
    let out = std::env::var("CO2_BENCH_OUT").expect("explicit output path required");
    let mode = std::env::var("CO2_BENCH_MODE").unwrap_or("strict".into());
    let n = env_usize("CO2_BENCH_N", 32);
    let width = env_usize("CO2_BENCH_WIDTH", 1).min(n).max(1);
    let fanin = env_usize("CO2_BENCH_FANIN", 1);
    let cycles = env_usize("CO2_BENCH_CYCLES", 30);
    let payload = env_usize("CO2_BENCH_PAYLOAD", 64);
    let equal = env_usize("CO2_BENCH_EQUAL", 100);
    let guards = env_usize("CO2_BENCH_GUARDS", 1);
    let every = env_usize("CO2_BENCH_COLLECT", 5);
    let keep = env_usize("CO2_BENCH_KEEP", 0);
    let work = env_usize("CO2_BENCH_WORK_US", 0);
    let workers = env_usize("CO2_BENCH_WORKERS", 1);
    assert!(cycles > 0 && guards > 0 && equal <= 100);
    let base_heap = LIVE.load(Ordering::Relaxed);
    PEAK.store(base_heap, Ordering::Relaxed);
    let rss_before = rss();
    let c = Arc::new(mode_core(&mode, keep, guards));
    let shape = std::env::var("CO2_BENCH_SHAPE").unwrap_or("layered".into());
    let edges = if shape == "star" {
        (0..n)
            .map(|i| if i == 0 { vec![] } else { vec![0] })
            .collect()
    } else {
        graph(n, width, fanin)
    };
    let mut depths = Vec::new();
    let mut fanout = vec![0usize; n];
    for ps in &edges {
        depths.push(
            ps.iter()
                .map(|p: &usize| depths[*p])
                .max()
                .unwrap_or(0usize)
                + 1,
        );
        for p in ps {
            fanout[*p] += 1;
        }
    }
    let mut m = Metrics::default();
    let mut ids: Vec<ArtifactId> = Vec::new();
    let mut values = Vec::new();
    let mut generations = vec![1u64; n];
    for (i, inputs) in edges.iter().enumerate() {
        let ps = inputs.iter().map(|p| ids[*p].clone()).collect::<Vec<_>>();
        let vs = inputs.iter().map(|p| values[*p]).collect::<Vec<_>>();
        let v = compute(&vs, i as u64 + 1, 0);
        values.push(v);
        ids.push(publish(
            &c,
            &mode,
            &format!("n{i}"),
            1,
            &ps,
            guards,
            payload,
            v,
            &mut m,
        ));
    }
    let setup_heap = LIVE.load(Ordering::Relaxed).saturating_sub(base_heap);
    let setup_stats = c.lifecycle_statistics().unwrap();
    m = Metrics::default();
    let mut e2e = Vec::new();
    let mut trend = Vec::new();
    let start = Instant::now();
    for cycle in 0..cycles {
        let begin = Instant::now();
        let root_value = if cycle * equal / 100 == (cycle + 1) * equal / 100 {
            values[0] + 1
        } else {
            values[0]
        };
        let v = compute(&[], root_value, work);
        values[0] = v;
        generations[0] += 1;
        ids[0] = publish(
            &c,
            &mode,
            "n0",
            generations[0],
            &[],
            guards,
            payload,
            v,
            &mut m,
        );
        let plan = m.timed("planning", || c.plan_actions().unwrap());
        for i in 1..n {
            let step = plan
                .steps
                .iter()
                .find(|s| s.computation.as_str() == format!("n{i}"))
                .unwrap();
            if step.validity == ContextValidity::Valid {
                continue;
            }
            if mode == "exact" && reconcile(&c, &ids[i], &mut m) {
                continue;
            }
            let vs = edges[i].iter().map(|p| values[*p]).collect::<Vec<_>>();
            let v = compute(&vs, i as u64 + 1, work);
            values[i] = v;
            generations[i] += 1;
            let ps = edges[i].iter().map(|p| ids[*p].clone()).collect::<Vec<_>>();
            ids[i] = publish(
                &c,
                &mode,
                &format!("n{i}"),
                generations[i],
                &ps,
                guards,
                payload,
                v,
                &mut m,
            );
        }
        if every > 0 && (cycle + 1) % every == 0 {
            m.timed("collection", || c.collect().unwrap());
        }
        e2e.push(begin.elapsed().as_nanos() as u64);
        if cycle == 0 || (cycle + 1) % 5 == 0 || cycle + 1 == cycles {
            let stats = c.lifecycle_statistics().unwrap();
            let witnesses = stats
                .capacities
                .get("continuity_witnesses")
                .map_or(0, |v| v.retained);
            trend.push(format!("{{\"cycle\":{},\"records\":{},\"witnesses\":{},\"logical_bytes\":{},\"heap_delta_bytes\":{}}}",cycle+1,stats.current_artifacts+stats.historical_artifacts,witnesses,stats.logical_payload_bytes,LIVE.load(Ordering::Relaxed).saturating_sub(base_heap)));
        }
    }
    let graph_elapsed = start.elapsed().as_nanos() as u64;
    let mut affected = vec![false; n];
    affected[0] = true;
    for i in 1..n {
        affected[i] = edges[i].iter().any(|p| affected[*p]);
    }
    let downstream = affected.iter().filter(|v| **v).count() - 1;
    let expected_avoided = if mode == "exact" {
        downstream * (cycles * equal / 100)
    } else {
        0
    };
    assert_eq!(m.avoided, expected_avoided as u64);
    assert_eq!(
        m.executions,
        (cycles * (downstream + 1) - expected_avoided) as u64
    );
    for (i, id) in ids.iter().enumerate() {
        let record = c.record(id).unwrap();
        assert_eq!(
            u64::from_le_bytes(record.artifact.value[..8].try_into().unwrap()),
            values[i]
        );
        if !edges[i].is_empty() {
            let inputs = edges[i].iter().map(|p| values[*p]).collect::<Vec<_>>();
            assert_eq!(values[i], compute(&inputs, i as u64 + 1, 0));
        }
    }

    let graph_executions = m.executions;
    let graph_avoided = m.avoided;
    let pre = c.lifecycle_statistics().unwrap();
    let pre_heap = LIVE.load(Ordering::Relaxed).saturating_sub(base_heap);
    let pre_rss = rss();
    m.timed("collection", || c.collect().unwrap());
    let post = c.lifecycle_statistics().unwrap();
    let post_heap = LIVE.load(Ordering::Relaxed).saturating_sub(base_heap);
    let post_rss = rss();
    // Separate concurrent workload: each worker owns an independent two-node branch.
    // Plan reads contend on the SAME authority; callers retain execution ownership.
    let mut branches = Vec::new();
    for w in 0..workers {
        let root = format!("w{w}-root");
        let leaf = format!("w{w}-leaf");
        let a = publish(
            &c,
            &mode,
            &root,
            1,
            &[],
            guards,
            payload,
            7,
            &mut Metrics::default(),
        );
        let b = publish(
            &c,
            &mode,
            &leaf,
            1,
            &[a],
            guards,
            payload,
            7,
            &mut Metrics::default(),
        );
        branches.push((root, leaf, b));
    }
    let barrier = Arc::new(Barrier::new(workers));
    let concurrent_start = Instant::now();
    let mut concurrent = Metrics::default();
    std::thread::scope(|scope| {
        let mut tasks = Vec::new();
        for (root, leaf, mut b) in branches {
            let c = c.clone();
            let mode = mode.clone();
            let barrier = barrier.clone();
            tasks.push(scope.spawn(move || {
                let mut mm = Metrics::default();
                let mut leaf_generation = 1;
                barrier.wait();
                for serial in 2..=cycles as u64 + 1 {
                    let v = compute(&[], 7, work);
                    let a = publish(&c, &mode, &root, serial, &[], guards, payload, v, &mut mm);
                    mm.timed("planning", || c.plan_actions().unwrap());
                    if mode != "exact" || !reconcile(&c, &b, &mut mm) {
                        leaf_generation += 1;
                        let v = compute(&[7], 0, work);
                        b = publish(
                            &c,
                            &mode,
                            &leaf,
                            leaf_generation,
                            &[a],
                            guards,
                            payload,
                            v,
                            &mut mm,
                        );
                    }
                    if every > 0 && (serial as usize).is_multiple_of(every) {
                        mm.timed("collection", || c.collect().unwrap());
                    }
                }
                mm
            }));
        }
        for task in tasks {
            concurrent.merge(task.join().unwrap());
        }
    });
    let concurrent_ns = concurrent_start.elapsed().as_nanos() as u64;
    let metrics_json = |metrics: &Metrics| {
        let rows=metrics.ops.iter().map(|(name,s)| {
            let stages=s.stages.iter().map(|(name,v)|format!("\"{name}\":{{\"calls\":{},\"inclusive_ns\":{},\"inclusive_allocated_bytes\":{}}}",v.calls,v.ns,v.allocated)).collect::<Vec<_>>().join(",");
            let (wait,hold,allocated)=if cfg!(feature="native-bench-instrumentation") {(summary(&s.wait),summary(&s.hold),s.allocations.to_string())} else {("null".into(),"null".into(),"null".into())};
            format!("\"{name}\":{{\"latency\":{},\"lock_wait\":{},\"lock_hold\":{},\"lock_acquisitions\":{},\"process_allocated_bytes_during_operations\":{},\"stages\":{{{}}}}}",summary(&s.latency),wait,hold,s.lock_calls,allocated,stages)
        }).collect::<Vec<_>>().join(",");
        format!("{{{rows}}}")
    };
    let compile_eq = cfg!(feature = "dependency-equivalence");
    let result = format!(
        concat!(
            "{{\"schema\":1,\"mode\":\"{}\",\"compiled_equivalence\":{},\"nodes\":{},\"width\":{},\"depth\":{},\"fanin\":{},\"fanout_max\":{},\"edges\":{},\"payload_bytes\":{},\"equal_percent\":{},\"guards\":{},\"cycles\":{},\"work_us\":{},\"workers\":{},\"collection_every\":{},\"retained_history_target\":{},",
            "\"graph\":{{\"elapsed_ns\":{},\"cycle_latency\":{},\"executions\":{},\"avoided_executions\":{},\"operations\":{}}},",
            "\"memory\":{{\"setup_heap_delta_bytes\":{},\"setup_logical_bytes\":{},\"before_collection_records\":{},\"after_collection_records\":{},\"before_collection_witnesses\":{},\"after_collection_witnesses\":{},\"before_collection_logical_bytes\":{},\"after_collection_logical_bytes\":{},\"before_collection_heap_delta_bytes\":{},\"after_collection_heap_delta_bytes\":{},\"rss_baseline_bytes\":{},\"rss_before_collection_bytes\":{},\"rss_after_collection_bytes\":{},\"peak_process_requested_heap_delta_bytes\":{},\"trend\":[{}]}},",
            "\"concurrent\":{{\"elapsed_ns\":{},\"publications\":{},\"reconciliations\":{},\"executions\":{},\"avoided_executions\":{},\"operations\":{}}}}}"
        ),
        mode,
        compile_eq,
        n,
        width,
        depths.iter().max().unwrap(),
        fanin,
        fanout.iter().max().unwrap(),
        edges.iter().map(Vec::len).sum::<usize>(),
        payload,
        equal,
        guards,
        cycles,
        work,
        workers,
        every,
        keep,
        graph_elapsed,
        summary(&e2e),
        graph_executions,
        graph_avoided,
        metrics_json(&m),
        setup_heap,
        setup_stats.logical_payload_bytes,
        pre.current_artifacts + pre.historical_artifacts,
        post.current_artifacts + post.historical_artifacts,
        pre.capacities
            .get("continuity_witnesses")
            .map_or(0, |v| v.retained),
        post.capacities
            .get("continuity_witnesses")
            .map_or(0, |v| v.retained),
        pre.logical_payload_bytes,
        post.logical_payload_bytes,
        pre_heap,
        post_heap,
        rss_before,
        pre_rss,
        post_rss,
        PEAK.load(Ordering::Relaxed).saturating_sub(base_heap),
        trend.join(","),
        concurrent_ns,
        concurrent.publications,
        concurrent.reconciliations,
        concurrent.executions,
        concurrent.avoided,
        metrics_json(&concurrent)
    );
    let result = result.replacen(
        "\"schema\":1",
        &format!(
            "\"schema\":2,\"instrumented\":{},\"direct_reconciliation\":{}",
            cfg!(all(test, feature = "native-bench-instrumentation")),
            std::env::var("CO2_BENCH_DIRECT").is_ok_and(|v| v == "1")
        ),
        1,
    );
    std::fs::write(out, result).unwrap();
}

#[cfg(all(
    feature = "dependency-equivalence",
    feature = "native-bench-instrumentation"
))]
#[test]
fn trace_confirms_one_operation_local_walk_and_direct_reconciliation() {
    let c = mode_core("exact", 0, 1);
    let mut setup = Metrics::default();
    let a = publish(&c, "exact", "root", 1, &[], 1, 64, 7, &mut setup);
    for i in 0..16 {
        publish(
            &c,
            "exact",
            &format!("independent{i}"),
            1,
            &[],
            1,
            64,
            7,
            &mut setup,
        );
    }
    let b = publish(&c, "exact", "leaf", 1, &[a], 1, 64, 7, &mut setup);
    publish(&c, "exact", "root", 2, &[], 1, 64, 7, &mut setup);
    let mut m = Metrics::default();
    m.timed("direct", || c.reconcile_reuse(&b).unwrap());
    assert_eq!(m.ops["direct"].stages["action_plan"].calls, 1);
    assert_eq!(m.ops["direct"].stages["native_node"].calls, 2);
    m.timed("full", || c.plan_actions().unwrap());
    assert_eq!(m.ops["full"].stages["native_node"].calls, 18);
    publish(&c, "exact", "root", 3, &[], 1, 64, 7, &mut setup);
    m.timed("preview", || c.assess_reuse(&b).unwrap());
    m.timed("reconcile", || c.reconcile_reuse(&b).unwrap());
    assert_eq!(
        m.ops["preview"].stages["native_node"].calls
            + m.ops["reconcile"].stages["native_node"].calls,
        4
    );
    let parents = (0..16)
        .map(|i| ArtifactId::from(format!("independent{i}-r1")))
        .collect::<Vec<_>>();
    let wide = publish(&c, "exact", "wide", 1, &parents, 1, 64, 7, &mut setup);
    m.timed("wide_read", || c.current_validity(&wide).unwrap());
    assert_eq!(m.ops["wide_read"].stages["action_plan"].calls, 1);
    assert_eq!(m.ops["wide_read"].stages["native_node"].calls, 17);
}
