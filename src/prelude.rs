pub(crate) use crate::{APPLICATION_STATE, AppMsg, CONFIG, Page};
pub use adw::prelude::*;
pub use color_eyre::Result;
pub use color_eyre::eyre::eyre;
#[cfg(not(feature = "demo"))]
pub use color_eyre::eyre::{ContextCompat, OptionExt, WrapErr, bail};
pub use itertools::Itertools;
pub use relm4::{adw, gtk, prelude::*};

macro_rules! t {
    ($msgid:literal $($tt:tt)*) => {
        i18n_embed_fl::fl!($crate::LL.read(), $msgid $($tt)*)
    };
}

pub(crate) use t;
