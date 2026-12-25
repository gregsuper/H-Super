mod display_input;
mod gpu;
mod hid_dialogs;
mod power;
mod process;

pub use display_input::*;
pub use gpu::*;
pub use hid_dialogs::*;
pub use power::*;
pub use process::*;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

pub(crate) fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
