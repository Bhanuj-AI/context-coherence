//! Authority-owner validation/installers, deliberately outside generic admission.
//! Third-party native extension builds add reviewed factories here; they do not
//! change Co2 core, SPI contracts or provider_bridge.rs. No Python callbacks.
#[cfg(any(feature = "wasmtime-provider", feature = "expression-provider"))]
use super::provider_bridge::{NativeProviderInstallation, host_error};
#[cfg(any(feature = "wasmtime-provider", feature = "expression-provider"))]
use co2_provider_host::{ProfileReviewV1, ReviewedInstallationV1};
#[cfg(any(feature = "wasmtime-provider", feature = "expression-provider"))]
use co2_provider_spi::ExecutionProfileV1;
#[cfg(feature = "wasmtime-provider")]
use co2_provider_spi::RuntimeEnforcementProviderV1;
use pyo3::prelude::*;
#[cfg(any(feature = "wasmtime-provider", feature = "expression-provider"))]
use std::sync::Arc;

#[cfg(feature = "wasmtime-provider")]
#[pyfunction]
fn wasmtime_installation_v1() -> PyResult<NativeProviderInstallation> {
    let implementation = Arc::new(co2_wasmtime_reference_provider::WasmtimeReferenceProvider);
    let offered = implementation
        .profiles()
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(e.to_string()))?;
    // Owner review whitelist: never auto-approve arbitrary advertised profiles.
    let reviews = offered
        .into_iter()
        .filter(|p| {
            matches!(
                p.id.as_str(),
                "co2-local-broker-i64/2" | "co2-local-broker-i64/2-tight"
            )
        })
        .map(|advertised| ProfileReviewV1 {
            profile: ExecutionProfileV1 {
                id: advertised.id,
                version: advertised.version,
                boundary: "broker-only-core-wasm-i64".into(),
                max_workload_bytes: 16384,
                max_input_bytes: 8,
                max_output_bytes: 8,
            },
            validation_reference: "ADR0011/wasmtime-local-validation-v1".into(),
        })
        .collect();
    Ok(NativeProviderInstallation {
        inner: ReviewedInstallationV1::install(implementation, reviews).map_err(host_error)?,
    })
}
#[cfg(feature = "expression-provider")]
#[pyfunction]
fn expression_installation_v1() -> PyResult<NativeProviderInstallation> {
    let implementation = Arc::new(co2_bounded_expression_provider::BoundedExpressionProvider);
    let review = ProfileReviewV1 {
        profile: ExecutionProfileV1 {
            id: "bounded-expression/1".into(),
            version: "expr1.0;nodes256;depth32;i64-checked".into(),
            boundary: "closed-expression-language;broker-only-inputs;no-host-code".into(),
            max_workload_bytes: 4096,
            max_input_bytes: 32,
            max_output_bytes: 20,
        },
        validation_reference: "ADR0011/bounded-expression-validation-v1".into(),
    };
    Ok(NativeProviderInstallation {
        inner: ReviewedInstallationV1::install(implementation, vec![review]).map_err(host_error)?,
    })
}
#[pyfunction]
fn available_provider_implementations() -> Vec<&'static str> {
    vec![
        #[cfg(feature = "wasmtime-provider")]
        "co2.wasmtime-reference",
        #[cfg(feature = "expression-provider")]
        "co2.bounded-expression",
    ]
}
pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(available_provider_implementations, m)?)?;
    #[cfg(feature = "wasmtime-provider")]
    m.add_function(wrap_pyfunction!(wasmtime_installation_v1, m)?)?;
    #[cfg(feature = "expression-provider")]
    m.add_function(wrap_pyfunction!(expression_installation_v1, m)?)?;
    Ok(())
}
