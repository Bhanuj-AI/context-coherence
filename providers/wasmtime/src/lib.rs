//! Optional Wasmtime SPI implementation. No dependency on co2-core or provider-host.
use co2_provider_spi::*;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::ffi::CString;
use std::sync::{Arc, Mutex};
const RUNNER: &str = include_str!("runner.py");
const SOURCE: &str = include_str!("lib.rs");
pub struct WasmtimeReferenceProvider;
fn runner<'py>(py: Python<'py>) -> PyResult<Bound<'py, PyModule>> {
    PyModule::from_code(
        py,
        &CString::new(RUNNER).expect("static runner"),
        c"<co2-wasmtime-provider>",
        c"_co2_wasmtime_provider",
    )
}
fn error(e: PyErr) -> ProviderError {
    ProviderError(e.to_string())
}
fn fuel(id: &str) -> Result<u64, ProviderError> {
    match id {
        "co2-local-broker-i64/2" => Ok(10000),
        "co2-local-broker-i64/2-tight" => Ok(8000),
        _ => Err(ProviderError("unsupported Wasmtime profile".into())),
    }
}
impl RuntimeEnforcementProviderV1 for WasmtimeReferenceProvider {
    fn identity(&self) -> ProviderIdentityV1 {
        ProviderIdentityV1 {
            implementation: "co2.wasmtime-reference".into(),
            version: "1.0.0".into(),
            spi: SPI_VERSION,
        }
    }
    fn profiles(&self) -> Result<Vec<ExecutionProfileV1>, ProviderError> {
        Python::attach(|py| {
            runner(py)?.getattr("check_runtime")?.call0()?;
            let platform = py.import("platform")?;
            let target = format!(
                "{}/{}",
                platform.call_method0("system")?.extract::<String>()?,
                platform.call_method0("machine")?.extract::<String>()?
            );
            let fingerprint: String = py
                .import("hashlib")?
                .call_method1(
                    "sha256",
                    (PyBytes::new(
                        py,
                        format!("{target}\n{RUNNER}\n{SOURCE}").as_bytes(),
                    ),),
                )?
                .call_method0("hexdigest")?
                .extract()?;
            Ok(["co2-local-broker-i64/2", "co2-local-broker-i64/2-tight"]
                .into_iter()
                .map(|id| ExecutionProfileV1 {
                    id: id.into(),
                    version: format!("spi1.0:{id}:{fingerprint}"),
                    boundary: "broker-only-core-wasm-i64".into(),
                    max_workload_bytes: 16384,
                    max_input_bytes: 8,
                    max_output_bytes: 8,
                })
                .collect())
        })
        .map_err(error)
    }
    fn validate(&self, p: &ExecutionProfileV1, workload: &[u8]) -> Result<(), ProviderError> {
        fuel(&p.id)?;
        if workload.len() > 16384 || !self.profiles()?.contains(p) {
            return Err(ProviderError(
                "unsupported/changed Wasmtime profile or workload limit".into(),
            ));
        }
        Ok(())
    }
    fn execute(
        &self,
        intent: &ExecutionIntentV1,
        broker: Arc<dyn DependencyBrokerV1>,
    ) -> Result<ExecutionOutputV1, ProviderError> {
        if intent.spi != SPI_VERSION || intent.provider != self.identity() {
            return Err(ProviderError("intent/provider mismatch".into()));
        }
        self.validate(&intent.profile, &intent.workload)?;
        let limit = fuel(&intent.profile.id)?;
        Python::attach(|py| {
            let native = Py::new(
                py,
                BrokerAdapter {
                    broker,
                    phase: Mutex::new(false),
                },
            )?;
            let value: i64 = runner(py)?
                .getattr("run")?
                .call1((PyBytes::new(py, &intent.workload), native, limit))?
                .extract()?;
            Ok(ExecutionOutputV1 {
                value: value.to_le_bytes().to_vec(),
            })
        })
        .map_err(error)
    }
}
#[pyclass(frozen)]
struct BrokerAdapter {
    broker: Arc<dyn DependencyBrokerV1>,
    phase: Mutex<bool>,
}
#[pymethods]
impl BrokerAdapter {
    fn enter_run(&self) -> PyResult<()> {
        *self
            .phase
            .lock()
            .map_err(|_| PyValueError::new_err("broker lock"))? = true;
        Ok(())
    }
    fn read(&self, handle: i32) -> PyResult<i64> {
        // Negative handles still go through the broker so a denied access is latched.
        let handle = usize::try_from(handle).unwrap_or(usize::MAX);
        let phase = if *self
            .phase
            .lock()
            .map_err(|_| PyValueError::new_err("broker lock"))?
        {
            "run"
        } else {
            "initialization"
        };
        let value = self
            .broker
            .read(handle, phase)
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(i64::from_le_bytes(value.try_into().map_err(|_| {
            PyValueError::new_err("unsupported i64 encoding")
        })?))
    }
}
