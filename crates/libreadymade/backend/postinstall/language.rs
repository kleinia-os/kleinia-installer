use color_eyre::Result;
use serde::{Deserialize, Serialize};

use super::{Context, PostInstallModule};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Language {
    pub lang: String,
}

impl PostInstallModule for Language {
    fn name(&self) -> &'static str {
        "Language"
    }

    fn run(&self, _context: &Context) -> Result<()> {
        std::fs::write("/etc/locale.conf", locale_conf(&self.lang))?;
        Ok(())
    }
}

/// The contents of `/etc/locale.conf` for the locale `lang`, such as `zh_CN`.
///
/// The file ends with a newline, as a text configuration file does.
fn locale_conf(lang: &str) -> Vec<u8> {
    // use UTF-8 locale, since the non-UTF-8 ones break stuff
    let lang = format!("{lang}.UTF-8");
    let lang = lang.as_bytes();
    // `LOCALE.CONF(5)`: /etc/locale.conf
    format_bytes::format_bytes!(
        b"LANG={}
LANGUAGE={}
LC_MESSAGES={}
",
        lang,
        lang,
        lang
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_locale_configuration_ends_with_a_newline() {
        let conf = locale_conf("zh_CN");

        assert_eq!(
            String::from_utf8(conf).unwrap(),
            "LANG=zh_CN.UTF-8\nLANGUAGE=zh_CN.UTF-8\nLC_MESSAGES=zh_CN.UTF-8\n"
        );
    }
}
