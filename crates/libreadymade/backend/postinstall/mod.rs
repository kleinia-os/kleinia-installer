use crate::prelude::*;

use cleanup_boot::CleanupBoot;
use color_eyre::Result;
use cryptsetup::CryptSetup;
use dracut::Dracut;
use efi_stub::EfiStub;
use enum_dispatch::enum_dispatch;
use fstab::Fstab;
use grub2::GRUB2;
use hostname::Hostname;
use initial_setup::InitialSetup;
use language::Language;
use prepare_fedora::PrepareFedora;
use reinstall_kernel::ReinstallKernel;
use script::Script;
use selinux::SELinux;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub mod cleanup_boot;
pub mod cryptsetup;
pub mod dracut;
pub mod efi_stub;
pub mod fstab;
pub mod grub2;
pub mod hostname;
pub mod initial_setup;
pub mod language;
pub mod prepare_fedora;
pub mod reinstall_kernel;
pub mod script;
pub mod selinux;

#[derive(serde::Serialize)]
pub struct Context {
    pub destination_disk: PathBuf,
    pub uefi: bool,
    // pub esp_partition: Option<String>,
    // Installs should always have an xbootldr partition
    // pub xbootldr_partition: String,
    // pub crypt_data: Option<CryptData>,
    pub mounts: Mounts,
}

#[enum_dispatch(Module)]
pub trait PostInstallModule {
    #[must_use]
    fn name(&self) -> &'static str;
    /// The programs of the installed system that [`Self::run`] calls, by file name.
    ///
    /// The pre-flight checks look them up in the image before the disk is touched, so that a
    /// module cannot fail for a program the image never shipped once the system has been copied.
    /// A module that calls no program of the installed system returns an empty list.
    #[must_use]
    fn requires_in_target(&self) -> &'static [&'static str] {
        &[]
    }
    /// Run the module inside the installed system.
    ///
    /// # Errors
    ///
    /// Returns an error if the module fails to configure the system.
    fn run(&self, context: &Context) -> Result<()>;
}

#[enum_dispatch]
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "module")]
pub enum Module {
    SELinux,
    Dracut,
    ReinstallKernel,
    GRUB2,
    CleanupBoot,
    PrepareFedora,
    EfiStub,
    InitialSetup,
    Language,
    Hostname,
    CryptSetup,
    Script,
    Fstab,
}
