//! What the Security tab shows. All of it is found on this computer. Why it is shown this way is in `docs/decisions.md`,
//! numbers 67 and 69 to 72.

pub mod download;
pub(crate) mod licenses;
mod lists;
pub mod lockfiles;
pub mod packages;
mod patterns;
pub mod requests;
pub mod rights;
pub(crate) mod sbom;
pub mod secrets;
pub mod updates;
mod versions;
