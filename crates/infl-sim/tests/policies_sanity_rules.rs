//! `policies_sanity.rs` with the Rules-reproducing Mlps on KDM and CLG instead of random weights
//! (`common::policies::weights()` by the crate name): the policy path itself changes nothing.

// The base files each load `common`, as two `*_banks` binaries would: on purpose.
#![allow(clippy::duplicate_mod)]

#[path = "policies_sanity.rs"]
mod suite;
