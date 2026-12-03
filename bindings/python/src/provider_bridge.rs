//! Provider-neutral Python/Rust transport. No runtime selection or sandbox code.
use super::{NativeCoherence, error, record};
use co2_provider_host::{
    EnrolledProviderV1, HostError, PrepareRequestV1, PreparedRunV1, ProviderAuthorityV1,
    ReviewedInstallationV1, VerifiedExecutionV1,
};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};
pub(super) fn host_error(e: HostError) -> PyErr {
    match e {
        HostError::Domain(e) => error(e),
        HostError::Provider(e) => PyValueError::new_err(e.to_string()),
    }
}
#[pyclass(frozen)]
pub(super) struct NativeProviderInstallation {
    pub(super) inner: ReviewedInstallationV1,
}
#[pymethods]
impl NativeProviderInstallation {
    #[getter]
    fn implementation(&self) -> &str {
        &self.inner.identity().implementation
    }
    #[getter]
    fn profiles(&self) -> Vec<String> {
        self.inner.profiles()
    }
}
#[pyclass(frozen)]
pub(super) struct NativeProviderAuthority {
    inner: ProviderAuthorityV1,
}
#[pymethods]
impl NativeProviderAuthority {
    #[new]
    fn new(authority: PyRef<'_, NativeCoherence>) -> Self {
        Self {
            inner: ProviderAuthorityV1::new(authority.inner.clone()),
        }
    }
    fn enroll(
        &self,
        py: Python<'_>,
        installation: PyRef<'_, NativeProviderInstallation>,
        name: String,
        configuration: String,
        profiles: Vec<String>,
    ) -> PyResult<NativeEnrolledProvider> {
        let installation = installation.inner.clone();
        let provider = py
            .detach(|| {
                self.inner
                    .enroll(installation, name, configuration, profiles)
            })
            .map_err(host_error)?;
        Ok(NativeEnrolledProvider { inner: provider })
    }
    fn provider(&self, py: Python<'_>, name: String) -> PyResult<NativeEnrolledProvider> {
        Ok(NativeEnrolledProvider {
            inner: py
                .detach(|| self.inner.provider(&name))
                .map_err(host_error)?,
        })
    }
    fn revoke(&self, py: Python<'_>, name: String) -> PyResult<()> {
        py.detach(|| self.inner.revoke(&name)).map_err(host_error)
    }
    fn admit<'py>(
        &self,
        py: Python<'py>,
        run: PyRef<'_, NativePreparedExecution>,
        evidence: PyRef<'_, NativeVerifiedExecution>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let run = run.inner.clone();
        let evidence = evidence.inner.clone();
        let result = py
            .detach(|| self.inner.admit(&run, &evidence))
            .map_err(host_error)?;
        record(py, &result)
    }
}
#[pyclass(frozen)]
pub(super) struct NativeEnrolledProvider {
    inner: EnrolledProviderV1,
}
type ResourceInput = (String, String, Vec<u8>);
#[pymethods]
impl NativeEnrolledProvider {
    fn new_identity(&self, py: Python<'_>, kind: &str) -> PyResult<String> {
        let kind = super::identity_kind(kind)?;
        py.detach(|| self.inner.new_identity(kind))
            .map_err(host_error)
    }
    fn new_identities(&self, py: Python<'_>, kinds: Vec<String>) -> PyResult<Vec<String>> {
        let kinds = kinds
            .iter()
            .map(|k| super::identity_kind(k))
            .collect::<PyResult<Vec<_>>>()?;
        py.detach(|| self.inner.new_identities(&kinds))
            .map(|values| values.into_iter().map(|r| r.value).collect())
            .map_err(host_error)
    }
    fn discard_identity(&self, py: Python<'_>, kind: &str, id: String) -> PyResult<()> {
        let kind = super::identity_kind(kind)?;
        py.detach(|| self.inner.discard_identity(kind, &id))
            .map_err(host_error)
    }

    #[getter]
    fn implementation(&self) -> &str {
        self.inner.implementation()
    }
    fn configure(
        &self,
        py: Python<'_>,
        computation: String,
        workload: Vec<u8>,
        profile: String,
        resources: Vec<String>,
        artifacts: Vec<String>,
    ) -> PyResult<()> {
        use co2_provider_spi::InputIdentityV1;
        let grants = resources
            .into_iter()
            .map(InputIdentityV1::Resource)
            .chain(artifacts.into_iter().map(InputIdentityV1::Artifact))
            .collect();
        py.detach(|| {
            self.inner
                .configure(&computation, &profile, &workload, grants)
        })
        .map_err(host_error)
    }
    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &self,
        py: Python<'_>,
        attempt: String,
        computation: String,
        execution: String,
        artifact: String,
        workload: Vec<u8>,
        profile: String,
        resources: Vec<ResourceInput>,
        artifacts: Vec<String>,
    ) -> PyResult<NativePreparedExecution> {
        use co2_provider_spi::ResourceSnapshotV1;
        let request = PrepareRequestV1 {
            computation,
            attempt,
            execution,
            artifact,
            profile,
            workload,
            resources: resources
                .into_iter()
                .map(|(r, v, value)| ResourceSnapshotV1 {
                    resource: r,
                    version: v,
                    value,
                })
                .collect(),
            artifacts,
        };
        Ok(NativePreparedExecution {
            inner: py
                .detach(|| self.inner.prepare(request))
                .map_err(host_error)?,
        })
    }
    fn execute(
        &self,
        py: Python<'_>,
        run: PyRef<'_, NativePreparedExecution>,
    ) -> PyResult<NativeVerifiedExecution> {
        let run = run.inner.clone();
        Ok(NativeVerifiedExecution {
            inner: py.detach(|| self.inner.execute(&run)).map_err(host_error)?,
        })
    }
}
#[pyclass(frozen)]
pub(super) struct NativePreparedExecution {
    inner: PreparedRunV1,
}
#[pymethods]
impl NativePreparedExecution {
    #[getter]
    fn attempt(&self) -> &str {
        self.inner.attempt()
    }
    #[getter]
    fn execution(&self) -> &str {
        self.inner.execution()
    }
    #[getter]
    fn artifact(&self) -> &str {
        self.inner.artifact()
    }
}
#[pyclass(frozen)]
pub(super) struct NativeVerifiedExecution {
    inner: VerifiedExecutionV1,
}
#[pymethods]
impl NativeVerifiedExecution {
    #[getter]
    fn output<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.inner.output())
    }
}
pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<NativeProviderAuthority>()?;
    m.add_class::<NativeProviderInstallation>()?;
    m.add_class::<NativeEnrolledProvider>()?;
    m.add_class::<NativePreparedExecution>()?;
    m.add_class::<NativeVerifiedExecution>()?;
    Ok(())
}
