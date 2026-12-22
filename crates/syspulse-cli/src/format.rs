pub use syspulse_core::format_bytes as bytes;

pub fn state(suspended: bool) -> &'static str {
    if suspended { "suspendido" } else { "" }
}
