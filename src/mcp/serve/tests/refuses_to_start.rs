use super::*;
use crate::embed::FixtureEmbedder;
use crate::store::{MemoryStore, StoreConfig};
use crate::types::EmbeddingContract;

fn backends() -> ResolvedBackends {
    ResolvedBackends {
        store: Box::new(MemoryStore::new()),
        embedder: Box::new(FixtureEmbedder::new()),
        store_cfg: StoreConfig {
            kind: Default::default(),
            dsn: None,
            path: None,
            vector_dim: None,
        },
        embedder_cfg: crate::embed::EmbedderConfig {
            // #176: tests that count embeds (and every other hand-built
            // ResolvedBackends here) turn the canary off; Warn is the
            // resolved-config default, not what a unit test wants.
            canary: crate::embed::canary::CanaryMode::Off,
            ..Default::default()
        },
        embedding: EmbeddingContract {
            kind: "fixture".into(),
            model: None,
            dim: 1024,
        },
        allow_embedding_mismatch: false,
        config: crate::Config::default(),
    }
}

#[tokio::test]
async fn serve_refuses_an_unauthenticated_non_loopback_bind() {
    let opts = ServeOptions {
        transport: Transport::Http,
        // The shape that actually ships by accident: bind-all in a
        // container, no token, reachable from the network.
        bind: "0.0.0.0".parse().expect("addr"),
        port: 0,
        ..ServeOptions::new("t87-refuse", "agent-a")
    };
    let err = serve(opts, backends())
        .await
        .expect_err("serve must refuse to start, not come up unauthenticated");
    let msg = err.to_string();
    assert!(msg.contains("refusing to start"), "{msg}");
    assert!(msg.contains(AUTH_TOKEN_ENV), "{msg}");
}

// The two *positive* legs — an HTTP bind that a token satisfies, and a
// stdio serve that ignores `--bind` entirely — are pinned by the unit
// tests on `authorize_bind` rather than through `serve`, deliberately.
// Driving either one end-to-end means actually starting a server in the
// test binary: the HTTP leg would bind 0.0.0.0 (firewall prompts, and a
// listening socket on every interface of a CI box), and the stdio leg
// would park a *blocking* read on the test harness's stdin — which
// `Runtime::drop` then waits for, hanging the suite on any machine where
// stdin is a TTY instead of EOF. Neither risk buys coverage the unit
// tests do not already give.

/// #32 PR 6 review L5: a library caller's `idle_detach` of zero is refused
/// before any lease, as `[serve] idle_detach_secs = 0` is.
#[tokio::test]
async fn serve_refuses_a_zero_idle_detach() {
    let mut opts = ServeOptions {
        transport: Transport::Http,
        port: 0,
        ..ServeOptions::new("pr6-l5-refuse", "agent-a")
    };
    opts.bounds.idle_detach = Duration::ZERO;
    let err = serve(opts, backends())
        .await
        .expect_err("a zero idle_detach is refused");
    assert!(err.to_string().contains("idle_detach"), "{err}");
}

/// #380: one file for the call ledger and the recall feedback events is
/// refused for a library caller too, before any lease and before either
/// writer could create it.
#[tokio::test]
async fn serve_refuses_one_file_for_the_ledger_and_the_feedback() {
    let dir = crate::test_util::ScratchDir::new("lambo-380-one-file");
    let mut opts = ServeOptions {
        transport: Transport::Http,
        port: 0,
        ..ServeOptions::new("fb-one-file", "agent-a")
    };
    opts.ledger = Some(dir.join("calls.jsonl"));
    opts.feedback = Some(dir.join("./calls.jsonl"));
    // Bounded: a serve that is not refused serves until it is stopped.
    let refused = tokio::time::timeout(Duration::from_secs(20), serve(opts, backends()));
    let err = refused
        .await
        .expect("refused at once")
        .expect_err("one file is refused");
    assert!(err.to_string().contains("name one file"), "{err}");
    assert!(!dir.join("calls.jsonl").exists());
}

/// #33 PR 3: a credential that reaches a layered session but not its layer
/// refuses the start, through the real entry point, before any lease.
#[tokio::test]
async fn serve_refuses_a_credential_that_reaches_a_session_but_not_its_layer() {
    let cfg = crate::LamboFile::from_toml_str(
        "[serve]\nsessions = [\"pr3-proj\", \"general\"]\nlayers = [\"general\"]\n",
    )
    .expect("parse")
    .serve;
    let mut opts = ServeOptions {
        transport: Transport::Http,
        port: 0,
        ..ServeOptions::new("pr3-proj", "agent-a")
    };
    opts.sessions = cfg.sessions.clone();
    opts.layers = cfg.resolve_layers(&cfg.sessions).expect("resolve");
    opts.credentials = vec![crate::config::ServeCredential {
        grant: crate::surface::session::SessionGrant::new(
            "narrow",
            crate::surface::session::SessionScope::new(
                [crate::surface::session::parse_addressed("pr3-proj").expect("id")],
                false,
                None,
            ),
            Default::default(),
        ),
        token: SecretToken::new(["fake", "narrow", "pr3"].join("-")).expect("token"),
    }];
    // The store, shared with the test so it can look for a lease after.
    let probe = std::sync::Arc::new(MemoryStore::new());
    let mut backends = backends();
    backends.store = Box::new(crate::test_util::VectorSearchable(std::sync::Arc::clone(
        &probe,
    )));
    let err = serve(opts, backends)
        .await
        .expect_err("the start is refused");
    assert!(
        err.to_string()
            .contains("reaches \"pr3-proj\" but not its layer \"general\""),
        "{err}"
    );
    for session in ["pr3-proj", "general"] {
        assert!(
            crate::store::GraphStore::read_lease(
                probe.as_ref(),
                &crate::types::SessionId::new(session),
            )
            .await
            .expect("read")
            .is_none(),
            "no lease was taken for {session}"
        );
    }
}
