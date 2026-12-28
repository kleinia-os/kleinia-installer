#![allow(clippy::str_to_string)]
use crate::prelude::*;
use libreadymade::consts::repart_dir;
use serde::{Deserialize, Serialize};
use serde_valid::{Validate, toml::FromTomlStr};

use libreadymade::backend::postinstall::Module;

#[cfg(not(debug_assertions))]
const DEFAULT_CFG_PATH: &str = "/etc/readymade.toml";

#[cfg(debug_assertions)]
const DEFAULT_CFG_PATH: &str = "crates/libreadymade/templates/ultramarine.toml";

#[derive(Deserialize, Serialize, Default, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CopyMode {
    #[default]
    Repart,
    Bootc,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InstallationType {
    WholeDisk,
    DualBoot(u64),
    ChromebookInstall,
    Custom,
}

#[derive(Deserialize, Serialize, Validate, Default, Debug, Clone, PartialEq, Eq)]
pub struct Install {
    #[validate(min_items = 1)]
    pub allowed_installtypes: Vec<InstallationType>,
    #[serde(default)]
    pub copy_mode: CopyMode,
    pub bootc_imgref: Option<String>,
    pub bootc_target_imgref: Option<String>,
    #[serde(default)]
    pub bootc_enforce_sigpolicy: bool,
    pub bootc_kargs: Option<Vec<String>>,
    pub bootc_args: Option<Vec<String>>,
}

#[derive(Deserialize, Serialize, Default, Debug, Clone, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    #[serde(default)]
    pub bios_support: bool,
}

#[derive(Deserialize, Serialize, Validate, Default, Debug, Clone, PartialEq, Eq)]
pub struct ReadymadeConfig {
    #[serde(default)]
    pub no_langpage: bool,
    pub distro: Distro,
    pub install: Install,
    pub postinstall: Vec<Module>,
}

impl Distro {
    /// The name without a trailing codename in parentheses: `Kleinia 0.1 (Aloe)` is `Kleinia 0.1`.
    pub fn title(&self) -> &str {
        self.name
            .strip_suffix(')')
            .and_then(|name| name.rsplit_once(" ("))
            .map_or(&self.name, |(title, _)| title)
    }

    /// The title without a trailing version: `Kleinia 0.1 (Aloe)` is `Kleinia`.
    pub fn short_name(&self) -> String {
        let title = self.title();
        title
            .rsplit_once(' ')
            .filter(|(_, version)| version.starts_with(|c: char| c.is_ascii_digit()))
            .map_or(title, |(name, _)| name)
            .to_owned()
    }
}

impl ReadymadeConfig {
    #[must_use]
    pub fn to_bootc_copy_source(&self) -> Option<String> {
        let s = self.install.bootc_imgref.clone();
        s.filter(|_| self.install.copy_mode == crate::cfg::CopyMode::Bootc)
            .or_else(|| std::env::var("COPY_SOURCE").ok())
    }
    #[must_use]
    pub fn to_bootc_target_copy_source(&self) -> Option<String> {
        let s = self.install.bootc_target_imgref.clone();
        s.filter(|_| self.install.copy_mode == crate::cfg::CopyMode::Bootc)
            .or_else(|| std::env::var("TARGET_COPY_SOURCE").ok())
    }
}

impl InstallationType {
    #[must_use]
    pub fn cfgdir(&self, is_bootc: bool) -> std::path::PathBuf {
        match self {
            Self::ChromebookInstall => repart_dir().join("chromebookinstall"),
            Self::WholeDisk if is_bootc => repart_dir().join("bootcwholedisk"),
            Self::WholeDisk => repart_dir().join("wholedisk"),
            Self::DualBoot(_) => repart_dir().join("dualboot"),
            Self::Custom => unreachable!("custom installs do not use repart templates"),
        }
    }
}

/// # Errors
/// - cannot read config file
#[allow(clippy::module_name_repetitions)]
#[tracing::instrument]
pub fn get_cfg() -> Result<ReadymadeConfig> {
    let path = std::env::var("READYMADE_CONFIG");
    match &path {
        Err(std::env::VarError::NotUnicode(s)) => {
            tracing::error!(
                ?s,
                "Cannot parse READYMADE_CONFIG due to invalid unicode; falling back to {DEFAULT_CFG_PATH}"
            );
        }
        Ok(p) => tracing::debug!("Using READYMADE_CONFIG={p}"),
        Err(std::env::VarError::NotPresent) => tracing::trace!("Using {DEFAULT_CFG_PATH}"),
    }
    let path = path.as_deref().unwrap_or(DEFAULT_CFG_PATH);
    let toml = std::fs::read_to_string(path)
        .map_err(|e| eyre!("Cannot read config file at {path:?}").wrap_err(e))?;
    Ok(ReadymadeConfig::from_toml_str(&toml)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distro_names_are_shortened() {
        let names = |name: &str| {
            let distro = Distro {
                name: name.to_owned(),
                ..Distro::default()
            };
            (distro.title().to_owned(), distro.short_name())
        };
        assert_eq!(
            names("Kleinia 0.1 (Aloe)"),
            ("Kleinia 0.1".to_owned(), "Kleinia".to_owned())
        );
        assert_eq!(
            names("Ultramarine Linux"),
            (
                "Ultramarine Linux".to_owned(),
                "Ultramarine Linux".to_owned()
            )
        );
    }

    #[test]
    fn test_cfg() {
        assert_eq!(
            ReadymadeConfig::from_toml_str(
                r#"
                [distro]
                name = "Ultramarine Linux"

                [install]
                allowed_installtypes = ["chromebookinstall"]
                copy_mode = "bootc"

                [[postinstall]]
                module = "GRUB2"

                [[postinstall]]
                module = "CleanupBoot"

                [[postinstall]]
                module = "ReinstallKernel"

                [[postinstall]]
                module = "Dracut"

                [[postinstall]]
                module = "PrepareFedora"

                [[postinstall]]
                module = "SELinux"
                "#
            )
            .unwrap(),
            ReadymadeConfig {
                no_langpage: false,
                distro: Distro {
                    name: "Ultramarine Linux".into(),
                    bios_support: false,
                },
                install: Install {
                    allowed_installtypes: vec![InstallationType::ChromebookInstall],
                    copy_mode: CopyMode::Bootc,
                    bootc_imgref: None,
                    bootc_target_imgref: None,
                    bootc_enforce_sigpolicy: false,
                    bootc_kargs: None,
                    bootc_args: None,
                },
                postinstall: vec![
                    libreadymade::backend::postinstall::grub2::GRUB2.into(),
                    libreadymade::backend::postinstall::cleanup_boot::CleanupBoot.into(),
                    libreadymade::backend::postinstall::reinstall_kernel::ReinstallKernel.into(),
                    libreadymade::backend::postinstall::dracut::Dracut.into(),
                    libreadymade::backend::postinstall::prepare_fedora::PrepareFedora.into(),
                    libreadymade::backend::postinstall::selinux::SELinux.into(),
                ],
            },
        );
    }
}
