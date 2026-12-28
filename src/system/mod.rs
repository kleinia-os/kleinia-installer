//! Everything the interface asks of the computer it runs on.
//!
//! `live` works on the real disks. The `demo` feature replaces it at compile time with canned
//! data, so a demo build contains no code that can partition, unmount or restart anything.

#[cfg(feature = "demo")]
mod demo;
#[cfg(not(feature = "demo"))]
mod install;
#[cfg(not(feature = "demo"))]
mod live;

#[cfg(feature = "demo")]
pub use demo::*;
#[cfg(not(feature = "demo"))]
pub use install::install;
#[cfg(not(feature = "demo"))]
pub use live::*;

use crate::{cfg::ReadymadeConfig, state::ApplicationState};
use libreadymade::{
    playbook::{Phase, PlaybookProgress},
    prelude::Mounts,
};
use std::path::PathBuf;

/// Why a disk cannot be installed to right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskProblem {
    Mounted(Vec<MountedAt>),
    OpenBy(Vec<Process>),
    /// The check itself failed. The disk must be treated as in use.
    CheckFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountedAt {
    pub device: String,
    pub mountpoint: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    pub path: String,
    pub size: u64,
}

/// Everything needed to build a playbook, copied so that it can be done away from the UI thread.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "demo", allow(dead_code))]
pub struct InstallRequest {
    pub state: ApplicationState,
    pub config: ReadymadeConfig,
    pub custom_mounts: Option<Mounts>,
}

#[derive(Debug, Clone)]
pub enum InstallEvent {
    /// The phases that are going to run, in order.
    Plan(Vec<Phase>),
    /// The outcome of one check of the pre-flight phase, and what it found.
    Check {
        /// The name of the check, which the interface shows a title for.
        id: String,
        passed: bool,
        /// What the check found, in the words of the backend, or `None` when it has nothing to
        /// add. It is technical, so it is shown as it is rather than translated.
        detail: Option<String>,
    },
    Progress(PlaybookProgress),
}

/// How far the installation got before it failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailurePoint {
    /// Nothing was run, so the disk is as it was.
    NotStarted,
    /// The checks that run before the installation failed, so the disk is as it was.
    Preflight,
    During(Phase),
    /// The installer ran, but it is not known how far it got.
    Unknown,
}

#[derive(Debug, Clone)]
pub struct InstallFailure {
    pub point: FailurePoint,
    pub report: String,
}
