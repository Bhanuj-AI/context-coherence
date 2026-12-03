//! Isolated, opt-in release characterization. Rust allocations exclude C/SQLite.
use super::{driver, model::DomainImage};
use crate::*;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
struct Tracked;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
fn add(n: usize) {
    let current = LIVE.fetch_add(n, Ordering::Relaxed).saturating_add(n);
    PEAK.fetch_max(current, Ordering::Relaxed);
}
unsafe impl GlobalAlloc for Tracked {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            add(l.size())
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, n) };
        if !q.is_null() {
            if n >= l.size() {
                add(n - l.size())
            } else {
                LIVE.fetch_sub(l.size() - n, Ordering::Relaxed);
            }
        }
        q
    }
}
#[global_allocator]
static ALLOCATOR: Tracked = Tracked;
fn average(items: &[u64]) -> u64 {
    items.iter().sum::<u64>() / items.len().max(1) as u64
}
#[test]
#[ignore = "opt-in isolated release performance workload"]
fn characterize() {
    for (mode, n) in [
        ("fixed", 128),
        ("growing", 16),
        ("growing", 64),
        ("growing", 128),
    ] {
        let path =
            std::env::temp_dir().join(format!("co2-perf-{}-{mode}-{n}.db", std::process::id()));
        let c = driver::fresh(
            &path,
            LifecycleConfig {
                retention: Some(RetentionPolicy::default()),
                ..Default::default()
            },
        )
        .unwrap();
        c.register_resource("r".into(), "1".into()).unwrap();
        let baseline = LIVE.load(Ordering::Relaxed);
        PEAK.store(baseline, Ordering::Relaxed);
        let start = Instant::now();
        for i in 0..n {
            let a = format!("a/{i}");
            let comp = if mode == "fixed" {
                "fixed".to_owned()
            } else {
                format!("comp/{i}")
            };
            c.begin_with_execution(
                a.as_str().into(),
                comp.as_str().into(),
                &["r".into()],
                &[],
                ExecutionKind::Deterministic,
            )
            .unwrap();
            c.complete(&a.as_str().into(), a.as_str().into(), vec![7; 4096])
                .unwrap();
            if mode == "fixed" {
                c.collect().unwrap();
            }
        }
        let elapsed = start.elapsed().as_nanos();
        let peak = PEAK.load(Ordering::Relaxed).saturating_sub(baseline);
        let retained = LIVE.load(Ordering::Relaxed).saturating_sub(baseline);
        let s = c.state.lock().unwrap();
        let d = s.durable.as_ref().unwrap();
        let rows = d.samples.iter().collect::<Vec<_>>();
        let avg =
            |f: fn(&driver::Sample) -> u64| average(&rows.iter().map(|s| f(s)).collect::<Vec<_>>());
        let mut holds = rows.iter().map(|s| s.mutex_ns).collect::<Vec<_>>();
        holds.sort();
        assert_eq!(
            d.image,
            DomainImage::capture(&s, d.image.identity.clone()).unwrap()
        );
        println!(
            "CO2_PERF {{\"mode\":\"{mode}\",\"executions\":{n},\"samples\":{},\"elapsed_ns\":{elapsed},\"preparation_mean_ns\":{},\"engine_mean_ns\":{},\"serialization_mean_ns\":{},\"transaction_noncommit_mean_ns\":{},\"commit_mean_ns\":{},\"mutex_mean_ns\":{},\"mutex_p95_ns\":{},\"rust_peak_increment_bytes\":{peak},\"rust_retained_increment_bytes\":{retained},\"domain_image_bytes\":{},\"logical_section_bytes_written\":{},\"summed_observed_journal_lengths\":{},\"database_file_bytes\":{},\"transactions_excluding_create_and_resource\":{}}}",
            rows.len(),
            avg(|s| s.preparation_ns),
            avg(|s| s.engine_ns),
            avg(|s| s.serialization_ns),
            avg(|s| s.transaction_ns),
            avg(|s| s.commit_ns),
            avg(|s| s.mutex_ns),
            holds[holds.len() * 95 / 100],
            rows.last().unwrap().serialized_bytes,
            d.logical_bytes,
            d.journal_bytes,
            std::fs::metadata(&path).unwrap().len(),
            d.transactions - 2
        );
        drop(s);
        drop(c);
        std::fs::remove_file(path).unwrap();
    }
    // Native broker access: no fabricated publication or assurance. Fail the run
    // afterwards; actual provider admission correctness has a separate harness.
    let path = std::env::temp_dir().join(format!("co2-perf-broker-{}.db", std::process::id()));
    let c = driver::fresh(&path, LifecycleConfig::default()).unwrap();
    c.register_resource("r".into(), "1".into()).unwrap();
    let e = c
        .enroll_local(
            "p".into(),
            "1".into(),
            std::collections::BTreeMap::from([("profile".into(), "1".into())]),
        )
        .unwrap();
    let key = c
        .prepare_local(
            &e,
            crate::__provider_admission::ExecutionRequest {
                attempt: "a".into(),
                computation: "c".into(),
                execution: "exec".into(),
                artifact: "out".into(),
                profile: "profile".into(),
                workload_binding: vec![1],
                resources: vec![crate::__provider_admission::InputSnapshot {
                    resource: "r".into(),
                    version: "1".into(),
                    value: vec![0; 8],
                }],
                artifacts: vec![],
            },
        )
        .unwrap();
    c.start_local(&key).unwrap();
    let before = c
        .state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .transactions;
    let mut times = Vec::new();
    for _ in 0..64 {
        let t = Instant::now();
        c.read_local(&key, 0, "benchmark").unwrap();
        times.push(t.elapsed().as_nanos() as u64);
    }
    let transactions = c
        .state
        .lock()
        .unwrap()
        .durable
        .as_ref()
        .unwrap()
        .transactions
        - before;
    println!(
        "CO2_BROKER {{\"reads\":64,\"first_read_ns\":{},\"repeated_read_mean_ns\":{},\"read_transactions\":{transactions}}}",
        times[0],
        average(&times[1..])
    );
    assert_eq!(transactions, 1);
    c.fail_local(&key).unwrap();
    drop(c);
    std::fs::remove_file(path).unwrap();
}
