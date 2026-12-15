//! Explicit instrumentation-free native workload. Configuration uses CO2_BENCH_*.
#[cfg(not(test))]
pub use co2_core::*;
#[cfg(not(test))]
#[path = "../src/native_bench.rs"]
mod workload;
#[cfg(not(test))]
fn main() {
    workload::run_workload();
}
#[cfg(test)]
fn main() {}
