//! Private SQLite representation behind the public optional durable authority.
#![allow(dead_code)] // Private compatibility/test image helpers are not all used in every build.
mod codec;
pub(crate) mod driver;
#[cfg(feature = "dependency-equivalence")]
mod equivalence;
pub(crate) mod model;
pub(crate) mod ownership;
mod prepared;
pub(crate) mod recovery;
mod sqlite;
#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(crate) enum FoundationError {
    Invalid(&'static str),
    Unsupported(&'static str),
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    Domain(crate::Error),
}
impl From<rusqlite::Error> for FoundationError {
    fn from(v: rusqlite::Error) -> Self {
        Self::Sqlite(v)
    }
}
impl From<std::io::Error> for FoundationError {
    fn from(v: std::io::Error) -> Self {
        Self::Io(v)
    }
}
impl From<crate::Error> for FoundationError {
    fn from(v: crate::Error) -> Self {
        Self::Domain(v)
    }
}
pub(crate) type Result<T> = std::result::Result<T, FoundationError>;
pub(crate) fn require(ok: bool, why: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(FoundationError::Invalid(why))
    }
}

#[cfg(all(test, feature = "provider-admission"))]
mod authority_tests;
#[cfg(all(test, feature = "provider-admission"))]
mod performance;
#[cfg(all(test, feature = "provider-admission"))]
mod recovery_tests;

#[cfg(all(test, feature = "experimental-durable-equivalence"))]
mod equivalence_tests;
