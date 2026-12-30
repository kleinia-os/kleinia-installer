use color_eyre::{Result, eyre::eyre};
use serde::{Deserialize, Serialize};

use super::{Context, PostInstallModule};

/// The longest host name that can be set, in bytes, without the terminating NUL that
/// `HOST_NAME_MAX` counts.
const MAX_LEN: usize = 63;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Hostname {
    pub name: String,
}

impl PostInstallModule for Hostname {
    fn name(&self) -> &'static str {
        "Hostname"
    }

    fn run(&self, _context: &Context) -> Result<()> {
        // The name is already checked while it is typed, but a configuration file can carry any
        // string. Refusing it here keeps the installed system from receiving a name that systemd
        // would either reject or silently rewrite.
        if !valid_hostname(&self.name) {
            return Err(eyre!(
                "`{}` is not a valid host name: 1 to {MAX_LEN} characters, `a-z`, `0-9` and `-`, starting and ending with a letter or a digit",
                self.name
            ));
        }
        std::fs::write("/etc/hostname", hostname_file(&self.name))?;
        Ok(())
    }
}

/// Whether `name` is a single host name label that systemd keeps as it is.
///
/// The check is deliberately stricter than `hostname_cleanup` in systemd, which also accepts
/// what it can rewrite: a name that would come back changed from `hostnamectl --static` after
/// the installation is worse than a name that is refused here. Only lowercase letters, digits
/// and the hyphen are allowed, the name must not begin or end with a hyphen, and it must fit in
/// the 63 bytes of a label.
#[must_use]
pub fn valid_hostname(name: &str) -> bool {
    let bytes = name.as_bytes();
    let (Some(&first), Some(&last)) = (bytes.first(), bytes.last()) else {
        return false;
    };
    bytes.len() <= MAX_LEN
        && alnum(first)
        && alnum(last)
        && bytes.iter().all(|&byte| alnum(byte) || byte == b'-')
}

/// Whether `byte` is one of the lowercase letters and digits a host name label is made of.
const fn alnum(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

/// The contents of `/etc/hostname` for `name`.
///
/// The file holds the name on a line of its own, as every reader of it expects.
fn hostname_file(name: &str) -> String {
    format!("{name}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_names_are_lowercase_letters_digits_and_hyphens() {
        for name in ["a", "kleinia", "my-kleinia", "kleinia-1a2b", "0", "a-b"] {
            assert!(valid_hostname(name), "`{name}` should be valid");
        }
        for name in [
            "",
            "-kleinia",
            "kleinia-",
            "Kleinia",
            "my_kleinia",
            "my.kleinia",
            "kleinia local",
            "kleinia\n",
            &"a".repeat(MAX_LEN + 1),
        ] {
            assert!(!valid_hostname(name), "`{name}` should be invalid");
        }
        assert!(valid_hostname(&"a".repeat(MAX_LEN)));
    }

    #[test]
    fn the_host_name_file_ends_with_a_newline() {
        assert_eq!(hostname_file("my-kleinia"), "my-kleinia\n");
    }
}
