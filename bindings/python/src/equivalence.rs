//! Transport-only equivalence snapshots. Rust Core remains the sole authority.
use super::*;
use co2_core as core;
use core::equivalence as eq;
pub(super) type ContractInput = (String, Vec<(String, String)>, Vec<String>);
create_exception!(_native, EquivalenceError, Co2Error);
create_exception!(_native, EquivalenceDisabledError, EquivalenceError);
create_exception!(_native, InvalidContractError, EquivalenceError);
create_exception!(
    _native,
    UnsupportedEquivalenceLifecycleError,
    EquivalenceError
);
create_exception!(_native, ReuseIneligibleError, EquivalenceError);
pub(super) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("EquivalenceError", py.get_type::<EquivalenceError>())?;
    m.add(
        "EquivalenceDisabledError",
        py.get_type::<EquivalenceDisabledError>(),
    )?;
    m.add(
        "InvalidContractError",
        py.get_type::<InvalidContractError>(),
    )?;
    m.add(
        "UnsupportedEquivalenceLifecycleError",
        py.get_type::<UnsupportedEquivalenceLifecycleError>(),
    )?;
    m.add(
        "ReuseIneligibleError",
        py.get_type::<ReuseIneligibleError>(),
    )?;
    Ok(())
}
fn rejection(r: &eq::ReuseRejection) -> &'static str {
    match r {
        eq::ReuseRejection::Superseded => "superseded",
        eq::ReuseRejection::ExecutionNotEligible => "execution_not_eligible",
        eq::ReuseRejection::PrerequisiteNotReady => "prerequisite_not_ready",
        eq::ReuseRejection::StrictDependencyChanged => "strict_dependency_changed",
        eq::ReuseRejection::UpstreamUnresolved => "upstream_unresolved",
        eq::ReuseRejection::ValueChanged => "value_changed",
        eq::ReuseRejection::MandatoryControlChanged => "mandatory_control_changed",
        eq::ReuseRejection::MissingContract => "missing_contract",
    }
}
pub(super) fn error(py: Python<'_>, e: eq::EquivalenceError) -> PyErr {
    match e {
        eq::EquivalenceError::Core(e) => super::error(e),
        eq::EquivalenceError::Disabled => EquivalenceDisabledError::new_err(
            "dependency equivalence is disabled for this authority",
        ),
        eq::EquivalenceError::InvalidContract => {
            InvalidContractError::new_err("invalid trusted output contract")
        }
        eq::EquivalenceError::UnsupportedLifecycle => {
            UnsupportedEquivalenceLifecycleError::new_err(
                "unsupported equivalence limits or lifecycle",
            )
        }
        eq::EquivalenceError::Ineligible(reason) => {
            let name = rejection(&reason);
            let err = ReuseIneligibleError::new_err(name);
            let result = (|| -> PyResult<()> {
                let typed = py
                    .import("co2._models")?
                    .getattr("ReuseRejection")?
                    .call1((name,))?;
                err.value(py).setattr("reason", typed)?;
                Ok(())
            })();
            match result {
                Ok(()) => err,
                Err(e) => e,
            }
        }
    }
}
pub(super) fn contracts(values: Vec<ContractInput>) -> PyResult<Vec<eq::TrustedOutputContract>> {
    values
        .into_iter()
        .map(|(output, inputs, controls)| {
            Ok(eq::TrustedOutputContract {
                output: output.into(),
                mandatory_controls: controls.into_iter().map(Into::into).collect(),
                artifact_inputs: inputs
                    .into_iter()
                    .map(|(id, mode)| {
                        Ok((
                            id.into(),
                            match mode.as_str() {
                                "artifact_version" => eq::DependencySemantics::ArtifactVersion,
                                "exact_bytes" => eq::DependencySemantics::ExactBytes,
                                _ => {
                                    return Err(PyValueError::new_err(
                                        "invalid dependency semantics",
                                    ));
                                }
                            },
                        ))
                    })
                    .collect::<PyResult<_>>()?,
            })
        })
        .collect()
}
pub(super) fn coordinates<'py>(
    py: Python<'py>,
    c: &eq::OutputCoordinates,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("artifact_generation", c.artifact_generation)?;
    d.set_item("value_revision", c.value_revision)?;
    d.set_item("continuity_epoch", c.continuity_epoch)?;
    d.set_item("mandatory_guard_revision", c.mandatory_guard_revision)?;
    Ok(d)
}
fn bindings<'py>(py: Python<'py>, bs: &[eq::ArtifactBinding]) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for b in bs {
        let d = PyDict::new(py);
        d.set_item("artifact", b.artifact.as_str())?;
        d.set_item("coordinates", coordinates(py, &b.coordinates)?)?;
        list.append(d)?;
    }
    Ok(list)
}
fn dependencies<'py>(py: Python<'py>, ds: &[core::Dependency]) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for dep in ds {
        list.append(super::dependency(py, dep)?)?;
    }
    Ok(list)
}
fn contract<'py>(py: Python<'py>, c: &eq::TrustedOutputContract) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("output", c.output.as_str())?;
    d.set_item(
        "artifact_inputs",
        c.artifact_inputs
            .iter()
            .map(|(a, m)| {
                (
                    a.as_str(),
                    match m {
                        eq::DependencySemantics::ArtifactVersion => "artifact_version",
                        eq::DependencySemantics::ExactBytes => "exact_bytes",
                    },
                )
            })
            .collect::<Vec<_>>(),
    )?;
    d.set_item(
        "mandatory_controls",
        c.mandatory_controls
            .iter()
            .map(|r| r.as_str())
            .collect::<Vec<_>>(),
    )?;
    Ok(d)
}
pub(super) fn witness<'py>(
    py: Python<'py>,
    w: &eq::ContinuityWitness,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("artifact", w.artifact.as_str())?;
    d.set_item("previous_epoch", w.previous_epoch)?;
    d.set_item("epoch", w.epoch)?;
    d.set_item(
        "effective_dependencies",
        dependencies(py, &w.effective_dependencies)?,
    )?;
    d.set_item("artifact_bindings", bindings(py, &w.artifact_bindings)?)?;
    Ok(d)
}
pub(super) fn current<'py>(
    py: Python<'py>,
    v: &eq::CurrentValidity,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item(
        "captured_artifact_bindings",
        bindings(py, &v.captured_artifact_bindings)?,
    )?;
    d.set_item(
        "contract",
        v.contract.as_ref().map(|c| contract(py, c)).transpose()?,
    )?;
    let status = PyDict::new(py);
    match &v.status {
        core::ArtifactStatus::Current(v) => {
            status.set_item("kind", "current")?;
            status.set_item("validity", validity_name(*v))?;
        }
        core::ArtifactStatus::Superseded { current } => {
            status.set_item("kind", "superseded")?;
            status.set_item("current", current.as_str())?;
        }
    }
    d.set_item("status", status)?;
    d.set_item("coordinates", coordinates(py, &v.coordinates)?)?;
    let basis = PyDict::new(py);
    match v.basis {
        eq::ValidityBasis::OriginalPublication => {
            basis.set_item("kind", "original_publication")?;
            basis.set_item("epoch", py.None())?;
        }
        eq::ValidityBasis::ValueContinuity { epoch } => {
            basis.set_item("kind", "value_continuity")?;
            basis.set_item("epoch", epoch)?;
        }
    }
    d.set_item("basis", basis)?;
    d.set_item("original_snapshot_current", v.original_snapshot_current)?;
    d.set_item(
        "effective_dependencies",
        dependencies(py, &v.effective_dependencies)?,
    )?;
    Ok(d)
}
pub(super) fn assessment<'py>(
    py: Python<'py>,
    a: &eq::ReuseAssessment,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("artifact", a.artifact.as_str())?;
    d.set_item("context_validity", validity_name(a.context_validity))?;
    d.set_item("action", action_name(a.action))?;
    let e = PyDict::new(py);
    let (kind, reason) = match &a.eligibility {
        eq::ReuseEligibility::AlreadyReusable => ("already_reusable", None),
        eq::ReuseEligibility::ReconciliationEligible => ("reconciliation_eligible", None),
        eq::ReuseEligibility::Ineligible(r) => ("ineligible", Some(rejection(r))),
    };
    e.set_item("kind", kind)?;
    e.set_item("reason", reason)?;
    d.set_item("eligibility", e)?;
    Ok(d)
}
pub(super) fn outcome<'py>(
    py: Python<'py>,
    v: &eq::ReconciliationOutcome,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    match v {
        eq::ReconciliationOutcome::Unchanged => {
            d.set_item("kind", "unchanged")?;
            d.set_item("witness", py.None())?;
        }
        eq::ReconciliationOutcome::Reconciled(w) => {
            d.set_item("kind", "reconciled")?;
            d.set_item("witness", witness(py, w)?)?;
        }
    }
    Ok(d)
}
pub(super) fn statistics<'py>(
    py: Python<'py>,
    s: &eq::EquivalenceStatistics,
) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("retained_witnesses", s.retained_witnesses)?;
    d.set_item("retained_records", s.retained_records)?;
    d.set_item("captured_bindings", s.captured_bindings)?;
    d.set_item("guard_entries", s.guard_entries)?;
    d.set_item("logical_metadata_bytes", s.logical_metadata_bytes)?;
    d.set_item("reclaimed_witnesses", s.reclaimed_witnesses)?;
    Ok(d)
}
