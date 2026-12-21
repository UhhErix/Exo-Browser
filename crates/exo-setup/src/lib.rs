//! Exo's setup window, the same for Exo Launcher, Exo Browser and Exo Cinema.
//!
//! An app's setup program is a [`Product`] and a call to [`run`]. The window fronts the app's NSIS
//! engine, joined to the end of the setup program (see `protocol::read_trailer`): the engine runs
//! silently and writes its steps to a status file, and the window shows them.
//!
//! Installing starts as soon as the window opens; there is nothing to choose first. Closing the
//! window during a first install undoes it once the engine's current step ends. When it's done the
//! app opens and the window goes. Uninstalling asks once, with the choice to take the app's data too.
//!
//! This crate lives in Exo Launcher (`apps/launcher/native-ui/crates/exo-setup`); Exo Browser and Exo
//! Cinema carry a verbatim copy, checked by their `tools/sync-exo-kit.mjs`.

mod app;
pub mod host;
pub mod model;
pub mod product;
pub mod protocol;
pub mod view;

pub use app::run;
pub use product::Product;
