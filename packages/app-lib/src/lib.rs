/*!
# Theseus

Theseus is a library which provides utilities for launching minecraft, creating Modrinth mod packs,
and launching Modrinth mod packs
*/
#![warn(unused_import_braces)]
#![deny(unused_must_use)]
#![recursion_limit = "256"]

#[macro_use]
mod util;

mod api;
mod error;
mod event;
pub mod install;
mod launcher;
mod logger;
mod state;

pub use api::*;
pub use error::*;
#[cfg(feature = "export-ts")]
pub use event::export_app_event_bindings;
pub use event::{
    AppEvent, EventState, LoadingBar, LoadingBarType, emit::emit_loading,
    emit::emit_warning, emit::init_loading,
};
pub use logger::start_logger;
pub use state::State;
pub use util::fetch::DownloadReason;

/// Installs `ring` as the process-wide rustls crypto provider.
///
/// Must be called before any TLS connection is made: reqwest is built with
/// `rustls-no-provider` and the friends socket relies on the process default.
pub fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// User-Agent for HTTP requests made by the launcher, identifying it as
/// Saikinth (a fork of the Modrinth App) rather than the official app.
pub fn launcher_user_agent() -> String {
    const LAUNCHER_BASE_USER_AGENT: &str =
        concat!("Saikinth/", env!("CARGO_PKG_VERSION"));

    format!(
        "{} ({}; https://github.com/GSaiki26/saikinth)",
        LAUNCHER_BASE_USER_AGENT,
        std::env::consts::OS
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn launcher_user_agent_identifies_saikinth() {
        assert_eq!(
            super::launcher_user_agent(),
            format!(
                "Saikinth/{} ({}; https://github.com/GSaiki26/saikinth)",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS
            )
        );
    }
}
