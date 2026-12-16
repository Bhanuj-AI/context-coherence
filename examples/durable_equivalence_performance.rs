//! Isolated deterministic native qualification, no framework/provider/model execution.
#[cfg(all(
    feature = "experimental-durable-equivalence",
    feature = "durable-authority-tests"
))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use co2_core::equivalence::*;
    use co2_core::*;
    use std::time::{Duration, Instant};
    fn env(name: &str, default: &str) -> String {
        std::env::var(name).unwrap_or_else(|_| default.into())
    }
    fn compute(n: usize, work: u64) -> Vec<u8> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_micros(work) {
            std::hint::spin_loop();
        }
        vec![n as u8; 64]
    }
    fn quantile(v: &[u64], p: usize) -> u64 {
        let mut v = v.to_vec();
        v.sort_unstable();
        if v.is_empty() {
            0
        } else {
            v[((v.len() * p).div_ceil(100))
                .saturating_sub(1)
                .min(v.len() - 1)]
        }
    }
    let mode = env("CO2_DURABLE_MODE", "exact");
    let case = env("CO2_DURABLE_CASE", "small-chain");
    let (n, width, cycles, work, keep) = match case.as_str() {
        "small-chain" => (8, 1, 4, 0, 0),
        "large-chain" => (64, 1, 3, 0, 0),
        "high-fanin" => (32, 16, 3, 0, 0),
        "expensive-work" => (16, 1, 4, 10000, 0),
        "retained-history" => (16, 1, 8, 0, 32),
        _ => return Err("unknown case".into()),
    };
    if !["strict", "enabled-strict", "exact"].contains(&mode.as_str()) {
        return Err("unknown mode".into());
    }
    let dir = std::env::temp_dir().join(format!("co2-durable-perf-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let path = dir.join("state.db");
    let config = LifecycleConfig {
        retention: Some(RetentionPolicy {
            historical_artifacts: keep,
            terminal_attempts: keep,
        }),
        ..Default::default()
    };
    let c = if mode == "strict" {
        Coherence::create_durable(&path, config)?
    } else {
        Coherence::create_durable_with_dependency_equivalence(
            &path,
            config,
            EquivalenceLimits {
                max_witnesses: 8192,
                max_guard_entries: 4096,
            },
        )?
    };
    c.register_resource("data".into(), "1".into())?;
    if mode == "strict" {
        c.register_resource("code".into(), "1".into())?;
    } else {
        c.register_mandatory_resource("code".into(), "1".into())?;
    }
    let edges: Vec<Vec<usize>> = (0..n)
        .map(|i| {
            if width == 1 {
                if i == 0 { vec![] } else { vec![i - 1] }
            } else if i < width {
                vec![]
            } else {
                (0..width).collect()
            }
        })
        .collect();
    let roots = edges.iter().filter(|e| e.is_empty()).count();
    let mut ids: Vec<ArtifactId> = vec![];
    let publish = |c: &Coherence,
                   i: usize,
                   cycle: usize,
                   ids: &[ArtifactId],
                   cost: u64|
     -> Result<ArtifactId, Box<dyn std::error::Error>> {
        let attempt: AttemptId = format!("a/{cycle}/{i}").into();
        let artifact: ArtifactId = format!("out/{cycle}/{i}").into();
        let inputs = edges[i].iter().map(|p| ids[*p].clone()).collect::<Vec<_>>();
        let resources = if inputs.is_empty() {
            vec!["data".into(), "code".into()]
        } else {
            vec!["code".into()]
        };
        if mode == "strict" {
            c.begin_with_execution(
                attempt.clone(),
                format!("n{i:04}").into(),
                &resources,
                &inputs,
                ExecutionKind::Deterministic,
            )?;
        } else {
            c.begin_contracted(
                attempt.clone(),
                format!("n{i:04}").into(),
                &resources,
                &inputs,
                DependencyStrategy::InvocationLevel,
                ExecutionKind::Deterministic,
                &[TrustedOutputContract {
                    output: OutputId::default(),
                    artifact_inputs: inputs
                        .iter()
                        .cloned()
                        .map(|a| {
                            (
                                a,
                                if mode == "exact" {
                                    DependencySemantics::ExactBytes
                                } else {
                                    DependencySemantics::ArtifactVersion
                                },
                            )
                        })
                        .collect(),
                    mandatory_controls: vec!["code".into()],
                }],
            )?;
        }
        c.complete(&attempt, artifact.clone(), compute(i, cost))?;
        Ok(artifact)
    };
    for i in 0..n {
        ids.push(publish(&c, i, 0, &ids, 0)?);
    }
    let (start_tx, start_bytes, _) = __durable_tests::durable_samples(&c)?;
    let start_image = c.storage_statistics()?.logical_image_bytes;
    let mut publications = vec![];
    let mut reuses = vec![];
    let mut collections = vec![];
    let mut executions = 0;
    let mut reconciliations = 0;
    let start = Instant::now();
    for cycle in 1..=cycles {
        c.register_resource("data".into(), format!("{}", cycle + 1).into())?;
        for i in 0..n {
            if mode == "exact" && !edges[i].is_empty() {
                let now = Instant::now();
                let result = c.reconcile_reuse(&ids[i])?;
                reuses.push(now.elapsed().as_nanos() as u64);
                assert!(matches!(result, ReconciliationOutcome::Reconciled(_)));
                reconciliations += 1;
            } else {
                let now = Instant::now();
                ids[i] = publish(&c, i, cycle, &ids, work)?;
                publications.push(now.elapsed().as_nanos() as u64);
                executions += 1;
            }
        }
        c.plan_actions()?;
        if cycle % 2 == 0 {
            let now = Instant::now();
            c.collect()?;
            collections.push(now.elapsed().as_nanos() as u64);
        }
    }
    let now = Instant::now();
    c.collect()?;
    collections.push(now.elapsed().as_nanos() as u64);
    let elapsed = start.elapsed().as_nanos() as u64;
    assert_eq!(
        executions,
        if mode == "exact" {
            roots * cycles
        } else {
            n * cycles
        }
    );
    assert_eq!(
        reconciliations,
        if mode == "exact" {
            (n - roots) * cycles
        } else {
            0
        }
    );
    assert!(
        c.plan_actions()?
            .steps
            .iter()
            .all(|s| s.action == PlanAction::Reuse)
    );
    let (tx, bytes, samples) = __durable_tests::durable_samples(&c)?;
    let samples = samples
        .into_iter()
        .rev()
        .take((tx - start_tx) as usize)
        .collect::<Vec<_>>();
    let transactions = samples
        .iter()
        .map(|s| s.0.saturating_add(s.1))
        .collect::<Vec<_>>();
    let commits = samples.iter().map(|s| s.1).collect::<Vec<_>>();
    let storage = c.storage_statistics()?;
    let life = c.lifecycle_statistics()?;
    let witnesses = if mode == "strict" {
        0
    } else {
        c.equivalence_statistics()?.retained_witnesses
    };
    drop(c);
    let now = Instant::now();
    let c = if mode == "strict" {
        Coherence::open_durable(&path)?
    } else {
        Coherence::open_durable_with_dependency_equivalence(&path)?
    };
    let recovery = now.elapsed().as_nanos() as u64;
    let now = Instant::now();
    for resource in c.authority_status()?.pending_sources {
        c.reconcile_source(resource, "rechecked".into())?;
    }
    if mode != "strict" {
        c.acknowledge_durable_equivalence_recovery()?;
    }
    let readiness = now.elapsed().as_nanos() as u64;
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
        return Err("getrusage failed".into());
    }
    let rss = unsafe { usage.assume_init() }.ru_maxrss as u64;
    let peak = if cfg!(target_os = "macos") {
        rss
    } else {
        rss * 1024
    };
    println!(
        "{{\"schema\":1,\"case\":\"{case}\",\"mode\":\"{mode}\",\"nodes\":{n},\"fanin\":{width},\"cycles\":{cycles},\"work_us\":{work},\"retained_history_target\":{keep},\"elapsed_ns\":{elapsed},\"executions\":{executions},\"reconciliations\":{reconciliations},\"transactions\":{},\"logical_write_bytes\":{},\"initial_image_bytes\":{start_image},\"final_image_bytes\":{},\"database_bytes\":{},\"retained_records\":{},\"retained_witnesses\":{witnesses},\"transaction_window_samples\":{},\"transaction_p50_ns\":{},\"transaction_p95_ns\":{},\"transaction_p99_ns\":{},\"commit_p50_ns\":{},\"publication_p50_ns\":{},\"reconciliation_p50_ns\":{},\"reconciliation_p95_ns\":{},\"collection_total_ns\":{},\"recovery_open_ns\":{recovery},\"recovery_readiness_ns\":{readiness},\"peak_process_rss_bytes\":{peak}}}",
        tx - start_tx,
        bytes - start_bytes,
        storage.logical_image_bytes,
        storage.database_bytes,
        life.current_artifacts + life.historical_artifacts,
        samples.len(),
        quantile(&transactions, 50),
        quantile(&transactions, 95),
        quantile(&transactions, 99),
        quantile(&commits, 50),
        quantile(&publications, 50),
        quantile(&reuses, 50),
        quantile(&reuses, 95),
        collections.iter().sum::<u64>()
    );
    drop(c);
    if env("CO2_DURABLE_KEEP_DB", "0") != "1" {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}
#[cfg(not(all(
    feature = "experimental-durable-equivalence",
    feature = "durable-authority-tests"
)))]
fn main() {
    eprintln!("Requires --features experimental-durable-equivalence,durable-authority-tests");
}
