//! Slint UI shell for Devora. The UI is a thin layer: it renders state pushed
//! by the core and forwards user actions as callbacks.

slint::include_modules!();

/// Slint version the UI is compiled against. Keep in sync with the workspace
/// `slint` dependency in the root `Cargo.toml`.
pub const SLINT_VERSION: &str = "1.19.1";
