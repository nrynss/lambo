//! MCP tool surface for `lambo serve` (P8, spec §6.2).
//!
//! `lambo serve --session S --transport stdio|http` exposes seven tools —
//! `lambo_recall`, `lambo_derive`, `lambo_record_action`, `lambo_reserve`,
//! `lambo_inspect`, `lambo_saints`, `lambo_stats` — over the
//! [rmcp](https://docs.rs/rmcp) server SDK, plus `lambo_derive_image` (#22)
//! when the deployment can serve it (an embedder that embeds images, or
//! `[embedder] accept_client_vectors = true`).
//!
//! This is *Lambo's* MCP server, which agents use to **write** memory. It is
//! not CockroachDB's managed MCP server, which is separate, read-only, and used
//! to inspect the store underneath (spec §12.1).

pub mod endpoint;
pub mod proxy;
pub mod serve;
pub mod server;

pub use endpoint::SessionEndpoint;
pub use serve::{
    build_memory, check_bind, check_ledger, check_log_files, check_serve_credentials, pin_sessions,
    plan_layers, resolve_auth_token, resolve_serve_backends, serve, PinnedSessions, SecretToken,
    ServeOptions, SessionBounds, Transport, AUTH_TOKEN_ENV, DEFAULT_MAX_SESSIONS,
    DEFAULT_RATE_LIMIT_RPS,
};
pub use server::{FeedbackLog, LamboServer};

/// Initialise logging for a serve process.
///
/// **Diagnostics go to stderr, always.** Under `--transport stdio`, stdout is
/// the JSON-RPC channel: a single stray log line on it corrupts the framing and
/// the client drops the connection. Honouring `RUST_LOG` keeps the default
/// quiet enough for a client to launch this as a subprocess.
///
/// The default keeps `rmcp` at `warn`. At `trace` rmcp logs every request it
/// receives whole (3.13 and later; up to 3.12 it did so at `debug`), so an
/// operator who sets `RUST_LOG=rmcp=trace` gets each `lambo_derive_image`
/// image (up to 2.8 MB of base64), vector and caption in the log, as every
/// concept's text already was. At `debug` it logs a request's id and method
/// only, with one exception: a line of a line-framed transport (stdio, the
/// session endpoint) that it cannot read as a JSON-RPC message is logged
/// whole. Documented rather than overridden: an explicit `RUST_LOG` is the
/// operator's choice.
pub fn init_tracing() {
    use tracing_subscriber::EnvFilter;

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("lambo=info,rmcp=warn"));
    // A second `serve` in one process (tests) must not panic on re-init.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();
}
