use std::path::PathBuf;
use std::process::ExitCode;

use clap::{ArgAction, CommandFactory, Parser, Subcommand};
use lambo::cli::{CliError, ConceptKind};
use lambo::mcp::{PinnedSessions, ServeOptions, Transport};
use lambo::resolve::{resolve_embedder_only, ResolvedEmbedder};
use lambo::store::{GraphStore, StoreKind};
use lambo::{
    resolve_backends, resolve_from_config_path, resolve_store_only, LamboFile, ResolvedBackends,
};

/// Lambo — agentic graph memory (MCP server + CLI).
#[derive(Debug, Parser)]
#[command(name = "lambo", version, about, long_about = None)]
struct Cli {
    /// Process config (`lambo.toml`). Overrides: `LAMBO_CONFIG`, then `./lambo.toml`.
    /// Env always wins over file for set keys (Level B).
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Plan a session split without modifying the source, then write it offline.
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },
    /// Run the MCP server for a session (primary artifact).
    Serve {
        /// Session id this process owns (single-writer model, spec §2.2).
        /// Repeatable with --transport http: every session given is pinned
        /// (attached at startup) and served at /mcp/s/<session>, beside
        /// lambo.toml [serve] sessions; the first is the default, served at
        /// /mcp. A stdio serve takes at most one; without it, it uses the
        /// lambo.toml [[serve.projects]] entry covering its working directory
        /// (longest path wins), then [serve] default_session, and refuses if
        /// neither applies.
        #[arg(long)]
        session: Vec<String>,
        /// Agent identity this process writes as.
        #[arg(long, default_value = "lambo-serve")]
        agent: String,
        /// Transport: stdio | http
        #[arg(long, default_value = "stdio")]
        transport: String,
        /// HTTP port when transport=http
        #[arg(long, default_value_t = 7700)]
        port: u16,
        /// Bind address when transport=http. Loopback by default. Binding
        /// anywhere else REQUIRES a credential, --auth-token (or
        /// LAMBO_AUTH_TOKEN) or a [[serve.credential]] in lambo.toml: this
        /// process is a session *writer* and serve refuses to start otherwise.
        #[arg(long, default_value = "127.0.0.1")]
        bind: std::net::IpAddr,
        /// Bearer token for the HTTP transport: the credential named
        /// `default`, which reaches every pinned session, beside any
        /// [[serve.credential]] in lambo.toml. Prefer the LAMBO_AUTH_TOKEN
        /// env var, which overrides this flag — a token in argv is visible
        /// in `ps` and shell history. Once any credential exists every
        /// request must present one. Optional on loopback; a non-loopback
        /// bind needs this or a [[serve.credential]]. Ignored by
        /// --transport stdio.
        #[arg(long, value_name = "TOKEN", value_parser = AuthTokenArgParser)]
        auth_token: Option<AuthTokenArg>,
        /// Maximum concurrently live MCP sessions on the HTTP transport;
        /// further `initialize` requests are refused with 503. With several
        /// credentials each may hold an even share (this divided by their
        /// number, rounded down, at least 1).
        #[arg(long, default_value_t = lambo::mcp::DEFAULT_MAX_SESSIONS)]
        max_sessions: usize,
        /// Sustained HTTP request/second ceiling per credential (burst
        /// allowance is 2x). Set 0 to disable the limit.
        #[arg(long, default_value_t = lambo::mcp::DEFAULT_RATE_LIMIT_RPS)]
        rate_limit_rps: u32,
        /// DANGEROUS: attach despite a same-width stored/configured model-id mismatch.
        #[arg(long)]
        allow_embedding_mismatch: bool,
        /// Append one JSON line per MCP tool call to this path
        /// (append-only JSONL, created if absent). Off by default.
        ///
        /// Never affects a tool call: the write is buffered onto a dedicated
        /// writer thread and a stalled or unwritable path DROPS lines rather
        /// than failing or delaying anything, counting them in `lambo_stats`
        /// as `ledger_dropped_lines`. Rotation is yours (`logrotate`, or just
        /// `mv` it — the writer recreates the path on the next line).
        ///
        /// The file inherits the store's hygiene rules: keep it outside the
        /// repo (`~/lambo-dogfood/`), export only through the curated path.
        #[arg(long, value_name = "PATH")]
        ledger: Option<std::path::PathBuf>,
        /// Also append a `stats` heartbeat line to the ledger every N
        /// seconds: the `lambo_stats` payload plus process uptime and the
        /// binary's version and git sha. Requires --ledger. Off by default.
        #[arg(long, value_name = "SECS")]
        ledger_heartbeat: Option<u64>,
        /// EXPERIMENTAL: turn recall feedback on and append its events to
        /// this path (append-only JSONL, created if absent). Off by default.
        ///
        /// With it, every lambo_recall result carries a recall_id, and
        /// lambo_recall, lambo_derive and lambo_record_action accept a
        /// `feedback` object that says what an earlier recall did for the
        /// agent (lambo_recall also an `intent`). Nothing is ranked by it:
        /// the events are only recorded. Without the flag no tool accepts
        /// either field and nothing about the serve changes.
        ///
        /// Never affects a tool call: lines are dropped, and counted in
        /// `lambo_stats` as `feedback_dropped_lines`, rather than delaying
        /// anything. The file holds ids, agent ids and the values of a
        /// query's work tag, never query or memory text; keep it private,
        /// like the ledger. The ledger does hold such text, so one file for
        /// both flags is refused, and so are two new files whose paths differ
        /// only in letter case. A serve that proxies to another holder
        /// ignores the flag.
        #[arg(long, value_name = "PATH")]
        feedback: Option<std::path::PathBuf>,
    },
    /// Serve the read-only page for one or more sessions: live recall, the canonization feed, and durable counts.
    ///
    /// A reader process: it never takes the writer lease and exposes no mutating
    /// route, so it runs safely beside `lambo serve` on the same sessions.
    /// Loopback is unauthenticated by default; a non-loopback bind requires a
    /// credential (LAMBO_AUTH_TOKEN, --auth-token, a lambo.toml
    /// [[web.credential]] or a [[serve.credential]] inherited through [web]
    /// inherit_serve_credentials) and fails closed without one. LAMBO_AUTH_TOKEN reads
    /// every served session; a [[web.credential]] reads only its own scope.
    ServeWeb {
        /// Session to open a read-only window onto (reader process; does not
        /// take the writer lease). Repeatable, beside lambo.toml [web]
        /// sessions: each served session is read at /s/<session>/, and the
        /// first is also served at /. With more than one, every name must be
        /// 1 to 128 bytes of [A-Za-z0-9._:-].
        #[arg(
            long,
            help = "Session to open a read-only window onto (reader process; does not take the writer lease). Repeatable, beside lambo.toml [web] sessions: each is served at /s/<session>/, the first also at /."
        )]
        session: Vec<String>,
        /// HTTP port to listen on.
        #[arg(long, default_value_t = 7710, help = "HTTP port to listen on.")]
        port: u16,
        /// Bind address. Loopback by default — unauthenticated. A non-loopback
        /// bind REQUIRES a credential (--auth-token, LAMBO_AUTH_TOKEN, a
        /// lambo.toml [[web.credential]] or an inherited [[serve.credential]])
        /// and refuses to start without one.
        #[arg(
            long,
            default_value = "127.0.0.1",
            help = "Bind address. Loopback by default. A non-loopback bind requires a credential (--auth-token, LAMBO_AUTH_TOKEN, a lambo.toml [[web.credential]] or an inherited [[serve.credential]])."
        )]
        bind: std::net::IpAddr,
        /// Bearer token required on every request. Prefer the LAMBO_AUTH_TOKEN
        /// env var, which overrides this flag — a token in argv is visible in
        /// `ps` and shell history. Optional on loopback, mandatory on any other
        /// bind unless lambo.toml configures a credential: a [[web.credential]],
        /// or a [[serve.credential]] inherited through [web]
        /// inherit_serve_credentials. It reads
        /// every served session; [[web.credential]] entries read only their
        /// own.
        #[arg(long, value_name = "TOKEN", value_parser = WebAuthTokenParser)]
        auth_token: Option<lambo::cli::serve_web::AuthToken>,
        /// A Host (name or address, optionally :port) the portal also
        /// answers while no credential is configured, beside localhost,
        /// 127.0.0.1 and [::1] and lambo.toml [web] allowed_hosts. Needed
        /// behind a proxy that forwards its public name (DNS-rebinding
        /// defence). Repeatable; ignored once any credential is configured.
        #[arg(
            long = "allowed-host",
            value_name = "HOST",
            help = "A Host (name or address, optionally :port) the portal also answers while no credential is configured, beside localhost, 127.0.0.1 and [::1]. Needed behind a proxy that forwards its public name. Repeatable."
        )]
        allowed_host: Vec<String>,
        /// Never load the embedder (as lambo.toml [web] embedder = false):
        /// recall runs on its keyword and recent legs and, on a store that
        /// can search by vector, says the vector leg is off. Without it the
        /// embedder loads on the first recall that needs a query vector,
        /// never at startup.
        #[arg(
            long = "no-embedder",
            help = "Never load the embedder (as lambo.toml [web] embedder = false): recall runs on its keyword and recent legs and, on a store that can search by vector, says the vector leg is off. Without it the embedder loads on the first recall that needs one, never at startup."
        )]
        no_embedder: bool,
        /// Also serve every live, non-erased session in the store, including
        /// ones created after startup, to callers whose scope covers every
        /// served session (no credential on loopback, LAMBO_AUTH_TOKEN, a
        /// [[web.credential]] "*"). Same as lambo.toml [web]
        /// discover_sessions = true. Off by default.
        #[arg(
            long = "discover-sessions",
            help = "Also serve every live, non-erased session in the store, including ones created after startup, to callers whose scope covers every served session (no credential on loopback, LAMBO_AUTH_TOKEN, a [[web.credential]] \"*\"). Same as [web] discover_sessions = true. Off by default."
        )]
        discover_sessions: bool,
    },
    /// Scripted two-agent demo scenario (spec §13): two agents build one REST API, `user schema` earns Canonical, and the second agent's recall carries the blast-radius and conflict warnings.
    Demo {
        /// Scenario to run. Only `rest-api` exists in v0.1.
        #[arg(
            long,
            default_value = "rest-api",
            help = "Scenario to run. Only `rest-api` exists in v0.1."
        )]
        scenario: String,
        /// Session to write. Defaults to a fresh id per run; the scenario is not re-runnable into a used session (canonization state is not restored over one).
        #[arg(
            long,
            help = "Session to write. Defaults to a fresh id per run; the scenario is not re-runnable into a used session (canonization state is not restored over one)."
        )]
        session: Option<String>,
        /// DANGEROUS: attach despite a same-width stored/configured model-id mismatch.
        #[arg(long)]
        allow_embedding_mismatch: bool,
    },
    /// Recall relevant memory for a query and return the Lambo context block (canonical markers, blast-radius warnings, conflict lines).
    Recall {
        /// Session to recall against (reader process; does not take the writer lease).
        #[arg(
            long,
            help = "Session to recall against (reader process; does not take the writer lease)."
        )]
        session: String,
        /// Natural-language query. Optional with --image or --query-vector-json.
        #[arg(
            long,
            required_unless_present_any = ["image", "query_vector_json"],
            help = "Natural-language query. Optional with --image or --query-vector-json."
        )]
        query: Option<String>,
        /// Hits to return. Defaults to the session config's default_top_k.
        #[arg(
            long,
            help = "Hits to return. Defaults to the session config's default_top_k."
        )]
        top_k: Option<usize>,
        /// Token budget for the rendered context block.
        #[arg(long, help = "Token budget for the rendered context block.")]
        max_tokens: Option<usize>,
        /// Graph traversal depth for phase 2 expansion.
        #[arg(long, help = "Graph traversal depth for phase 2 expansion.")]
        traversal_depth: Option<usize>,
        /// Recall what is close to this PNG, JPEG or WebP file (at most 2 MiB, 4096 px a side), embedded by the configured embedder (#22). Not stored.
        #[arg(
            long,
            value_name = "PATH",
            conflicts_with = "query_vector_json",
            help = "Recall what is close to this PNG, JPEG or WebP file (at most 2 MiB, 4096 px a side), embedded by the configured embedder. Not stored."
        )]
        image: Option<PathBuf>,
        /// The --image file's MIME type (image/png, image/jpeg, image/webp). Default: read from the file; a mismatch is refused.
        #[arg(
            long,
            requires = "image",
            help = "The --image file's MIME type (image/png, image/jpeg, image/webp). Default: read from the file; a mismatch is refused."
        )]
        mime: Option<String>,
        /// Recall what is close to a vector in this session's space. For exact text replay, also pass --query-vector-as-text and the original --query.
        #[arg(
            long = "query-vector-json",
            value_name = "PATH",
            help = "Recall what is close to a vector: a JSON file {\"values\": [...], \"contract\": {\"kind\", \"model\", \"dim\"}} in this session's space. Needs [embedder] accept_client_vectors = true. For exact text replay, also pass --query-vector-as-text and the original --query."
        )]
        query_vector_json: Option<PathBuf>,
        /// Replay a text recall with the saved query-role vector. Requires the original --query.
        #[arg(long, requires_all = ["query", "query_vector_json"])]
        query_vector_as_text: bool,
    },
    /// Print text embeddings as JSON using the configured embedder, without opening a store.
    #[command(group(clap::ArgGroup::new("embed_input").required(true).args(["query", "document", "queries_file"])))]
    Embed {
        /// Embed text in the recall query role.
        #[arg(long, value_name = "TEXT")]
        query: Option<String>,
        /// Embed text in the document role.
        #[arg(long, value_name = "TEXT")]
        document: Option<String>,
        /// Frame --document with its original interaction text, as hybrid derive does.
        #[arg(long, requires = "document", value_name = "TEXT")]
        origin: Option<String>,
        /// Embed one query per UTF-8 line and print one JSON object per line.
        #[arg(long, value_name = "PATH")]
        queries_file: Option<PathBuf>,
    },
    /// List the session's canonical memories — concepts that earned Canonical status through the audited transition path.
    Saints {
        /// Session to list canonical memories from (reader process; does not take the writer lease).
        #[arg(
            long,
            help = "Session to list canonical memories from (reader process; does not take the writer lease)."
        )]
        session: String,
    },
    /// Inspect the neighbourhood around a concept: its type, canonization status, blast radius, the dependents it counts, why it is or is not promoted next, and typed edges out to a depth.
    Inspect {
        /// Session to inspect (reader process; does not take the writer lease).
        #[arg(
            long,
            help = "Session to inspect (reader process; does not take the writer lease)."
        )]
        session: String,
        /// Concept content (or a node UUID) to centre the neighbourhood on.
        #[arg(
            long,
            help = "Concept content (or a node UUID) to centre the neighbourhood on."
        )]
        focus: String,
        /// Hops out from the focus (default 2, max 5).
        #[arg(
            long,
            default_value_t = 2,
            help = "Hops out from the focus (default 2, max 5)."
        )]
        depth: usize,
    },
    /// Session health: node/edge/concept counts and canonization progress, or a store-wide per-session health view (`--store`). Writer-only flush lag is not visible to a reader process.
    Stats {
        /// Session to report (reader process; does not take the writer lease).
        #[arg(
            long,
            conflicts_with = "store",
            required_unless_present = "store",
            help = "Session to report (reader process; does not take the writer lease)."
        )]
        session: Option<String>,
        /// Report per-session counts, raw vector coverage, canonization status, live writer lease, and last-write time across the whole store (read-only, no lease, no embedder).
        #[arg(
            long,
            conflicts_with_all = ["session", "missing_vectors"],
            help = "Report per-session counts, raw vector coverage, canonization status, live writer lease, and last-write time across the whole store (read-only, no lease)."
        )]
        store: bool,
        /// List all concepts without vectors in the durable snapshot (requires --session).
        #[arg(long, conflicts_with = "store", requires = "session")]
        missing_vectors: bool,
        /// Emit machine-readable JSON (requires --store).
        #[arg(long, conflicts_with = "session", requires = "store")]
        json: bool,
    },
    /// Provision / migrate the durable store schema (SQLite and Postgres via init_schema, Cockroach via scripts/provision.sh).
    ///
    /// Does **not** construct the embedder (ops-only path). Still validates Level B
    /// store selection so a misconfigured `kind` fails closed early.
    Provision {
        /// Re-check every concept's canonical key even if the store records that
        /// a previous provision already re-keyed it (#148, #171, #301, #374). Use it
        /// after an older binary has written to a store that was already re-keyed.
        #[arg(
            long,
            help = "Re-check every concept's canonical key even if the store records that a previous provision already re-keyed it (#148, #171, #301, #374). Use it after an older binary has written to a store that was already re-keyed."
        )]
        rekey: bool,
    },
    /// Erase a whole session for account deletion: every node, edge, vector, canonization record and write intent, plus the session row with its embedding contract. A tombstone keeps the id from being written again. Safe to repeat. Refused while a live writer holds the session.
    ///
    /// Operator-only: the authority is access to the store, never an agent id.
    /// Does not construct the embedder. Prints one JSON report after the store
    /// committed; `already_absent: true` means nothing was left to remove.
    EraseSession {
        /// Session to erase.
        #[arg(long, help = "Session to erase.")]
        session: String,
        /// The session id again, exactly, to guard against typos. Nothing is erased when it differs.
        #[arg(
            long,
            help = "The session id again, exactly, to guard against typos. Nothing is erased when it differs."
        )]
        confirm: String,
    },
    /// Canonization tools for operators: a dry run of the evaluator, an alias backfill preview and a suspected-supersession report, each on a private copy of a SQLite store by default.
    ///
    /// Operator-only. Reads no lambo.toml and builds no embedder. Each command
    /// takes no lease and writes nothing but a scratch copy it removes, except
    /// `canon suspected --apply`, which takes the session's lease and records
    /// edges in the store file.
    Canon {
        #[command(subcommand)]
        action: CanonAction,
    },
    /// Preview or apply durable-name migration, reviewed alias repair, or a name for an existing concept. Uses the configured store without an embedder.
    Names {
        #[command(subcommand)]
        action: NamesAction,
    },
    /// Maintain the recall tier's index ([recall] in lambo.toml).
    ///
    /// Operator-only. Does not construct the embedder.
    RecallIndex {
        #[command(subcommand)]
        action: RecallIndexAction,
    },
    /// Derive concepts from the current interaction into session memory. Timestamps are stamped server-side; do not send one.
    Derive {
        /// Session this process writes (acquires the single-writer lease).
        #[arg(
            long,
            help = "Session this process writes (acquires the single-writer lease)."
        )]
        session: String,
        /// Agent identity stamped on the interaction and concepts.
        #[arg(long, help = "Agent identity stamped on the interaction and concepts.")]
        agent: String,
        /// The first concept's text.
        #[arg(long, help = "The first concept's text.")]
        content: String,
        /// Optional durable name for the first concept.
        #[arg(long)]
        name: Option<String>,
        /// The first concept's type: entity, logic, constraint, resource, or observation.
        #[arg(
            long,
            value_enum,
            help = "The first concept's type: entity, logic, constraint, resource, or observation."
        )]
        kind: ConceptKind,
        /// Hierarchy pair CHILD:PARENT (repeatable). Parent is right of the FIRST colon, child left — matching MCP WireParentOf. Only the first colon is the separator, so the parent may itself contain colons (e.g. an IPv6 CIDR like 2001:db8::/32).
        #[arg(
            long = "parent-of",
            value_name = "CHILD:PARENT",
            action = ArgAction::Append,
            help = "Hierarchy pair CHILD:PARENT (repeatable). Parent is right of the FIRST colon, child left — matching MCP WireParentOf. Only the first colon is the separator, so the parent may itself contain colons (e.g. an IPv6 CIDR like 2001:db8::/32)."
        )]
        parent_of: Vec<String>,
        /// Extra concept CONTENT:KIND (repeatable) so one invocation can match a multi-concept MCP lambo_derive.
        #[arg(
            long,
            value_name = "CONTENT:KIND",
            action = ArgAction::Append,
            help = "Extra concept CONTENT:KIND (repeatable) so one invocation can match a multi-concept MCP lambo_derive."
        )]
        concept: Vec<String>,
        /// An existing concept the first concept rests on (repeatable, at most 8): its 8-hex id from recall, its full node id or its exact content. Must match exactly one concept, or nothing is written.
        #[arg(
            long = "depends-on",
            value_name = "REF",
            action = ArgAction::Append,
            help = "An existing concept the first concept rests on (repeatable, at most 8): its 8-hex id from recall, its full node id or its exact content. Must match exactly one concept, or nothing is written."
        )]
        depends_on: Vec<String>,
        /// An existing concept the first concept contradicts (repeatable, at most 8): its 8-hex id from recall, its full node id or its exact content. Must match exactly one other concept, or nothing is written.
        #[arg(
            long = "against",
            value_name = "REF",
            action = ArgAction::Append,
            help = "An existing concept the first concept contradicts (repeatable, at most 8): its 8-hex id from recall, its full node id or its exact content. Must match exactly one other concept, or nothing is written."
        )]
        against: Vec<String>,
        /// DANGEROUS: attach despite a same-width stored/configured model-id mismatch.
        #[arg(long)]
        allow_embedding_mismatch: bool,
        /// Repository this call's path-like resource concepts and --parent-of ends belong to,
        /// such as github.com/acme/widgets: the same path in two repositories is then two
        /// concepts. Matched as exact text; omit it for the unscoped identity.
        #[arg(long, value_name = "REPO")]
        repo_scope: Option<String>,
    },
    /// Derive one image concept from a local image file or a client-computed vector file (#22). Its content is the caption plus [image:<id>] and its vector is the image's.
    DeriveImage {
        /// Session this process writes (acquires the single-writer lease).
        #[arg(
            long,
            help = "Session this process writes (acquires the single-writer lease)."
        )]
        session: String,
        /// Agent identity stamped on the interaction and concept.
        #[arg(long, help = "Agent identity stamped on the interaction and concept.")]
        agent: String,
        /// What the image is, in words: the concept's text. May not contain [image:.
        #[arg(
            long,
            help = "What the image is, in words: the concept's text. May not contain [image:."
        )]
        caption: String,
        /// The concept's type: entity, logic, constraint or resource (not observation).
        #[arg(
            long,
            value_enum,
            help = "The concept's type: entity, logic, constraint or resource (not observation)."
        )]
        kind: ConceptKind,
        /// Your id for the image, 1 to 64 of [a-z0-9]. Default: from the image's digest.
        #[arg(
            long = "image-id",
            value_name = "ID",
            help = "Your id for the image, 1 to 64 of [a-z0-9]. Default: from the image's digest."
        )]
        image_id: Option<String>,
        /// A PNG, JPEG or WebP file (at most 2 MiB, 4096 px a side) for the configured embedder to embed.
        #[arg(
            long,
            value_name = "PATH",
            conflicts_with = "vector_json",
            required_unless_present = "vector_json",
            help = "A PNG, JPEG or WebP file (at most 2 MiB, 4096 px a side) for the configured embedder to embed."
        )]
        image: Option<PathBuf>,
        /// The image's MIME type (image/png, image/jpeg, image/webp). Default: read from the file; a mismatch is refused.
        #[arg(
            long,
            requires = "image",
            help = "The image's MIME type (image/png, image/jpeg, image/webp). Default: read from the file; a mismatch is refused."
        )]
        mime: Option<String>,
        /// A JSON file {"values": [...], "contract": {"kind", "model", "dim"}} with a vector computed in this session's space. Needs [embedder] accept_client_vectors = true.
        #[arg(
            long = "vector-json",
            value_name = "PATH",
            help = "A JSON file {\"values\": [...], \"contract\": {\"kind\", \"model\", \"dim\"}} with a vector computed in this session's space. Needs [embedder] accept_client_vectors = true."
        )]
        vector_json: Option<PathBuf>,
        /// Hierarchy pair CHILD:PARENT (repeatable), as for derive. Name the image concept by its content, caption [image:<id>].
        #[arg(
            long = "parent-of",
            value_name = "CHILD:PARENT",
            action = ArgAction::Append,
            help = "Hierarchy pair CHILD:PARENT (repeatable), as for derive. Name the image concept by its content, caption [image:<id>]."
        )]
        parent_of: Vec<String>,
        /// DANGEROUS: attach despite a same-width stored/configured model-id mismatch.
        #[arg(long)]
        allow_embedding_mismatch: bool,
    },
    /// Record an action the agent took, with what it produces, modifies and depends on. Timestamps are stamped server-side; do not send one.
    RecordAction {
        /// Session this process writes (acquires the single-writer lease).
        #[arg(
            long,
            help = "Session this process writes (acquires the single-writer lease)."
        )]
        session: String,
        /// Agent identity stamped on the action.
        #[arg(long, help = "Agent identity stamped on the action.")]
        agent: String,
        /// The action taken — becomes a Resource concept.
        #[arg(long, help = "The action taken — becomes a Resource concept.")]
        action: String,
        /// Resources this action creates (Causal edges). Repeatable.
        #[arg(long, action = ArgAction::Append, help = "Resources this action creates (Causal edges). Repeatable.")]
        produces: Vec<String>,
        /// Resources this action mutates (Causal edges). Repeatable.
        #[arg(long, action = ArgAction::Append, help = "Resources this action mutates (Causal edges). Repeatable.")]
        modifies: Vec<String>,
        /// Things this action depends on (Dependency edges). Repeatable.
        #[arg(long = "depends-on", action = ArgAction::Append, help = "Things this action depends on (Dependency edges). Repeatable.")]
        depends_on: Vec<String>,
        /// An existing concept this action contradicts (repeatable, at most 8): its 8-hex id from recall, its full node id or its exact content. Must match exactly one concept, or nothing is written.
        #[arg(
            long = "against",
            value_name = "REF",
            action = ArgAction::Append,
            help = "An existing concept this action contradicts (repeatable, at most 8): its 8-hex id from recall, its full node id or its exact content. Must match exactly one concept, or nothing is written."
        )]
        against: Vec<String>,
        /// DANGEROUS: attach despite a same-width stored/configured model-id mismatch.
        #[arg(long)]
        allow_embedding_mismatch: bool,
        /// Repository this action's path-like --produces, --modifies and --depends-on entries
        /// belong to, such as github.com/acme/widgets: the same path in two repositories is
        /// then two concepts. Matched as exact text; omit it for the unscoped identity.
        #[arg(long, value_name = "REPO")]
        repo_scope: Option<String>,
    },
    /// Take a soft lock on a memory node before editing it. On the CLI the reservation ends when this process exits; it is not durable.
    Reserve {
        /// Session this process writes (acquires the single-writer lease).
        #[arg(
            long,
            help = "Session this process writes (acquires the single-writer lease)."
        )]
        session: String,
        /// Agent identity the soft lock is taken as.
        #[arg(long, help = "Agent identity the soft lock is taken as.")]
        agent: String,
        /// Node to reserve, as a UUID string (from recall or inspect).
        #[arg(
            long,
            help = "Node to reserve, as a UUID string (from recall or inspect)."
        )]
        node: String,
        /// Soft-lock lifetime in seconds (default 30, max 3600). On the CLI the reservation still ends when this process exits.
        #[arg(
            long = "ttl-seconds",
            help = "Soft-lock lifetime in seconds (default 30, max 3600). On the CLI the reservation still ends when this process exits."
        )]
        ttl_seconds: Option<u64>,
        /// DANGEROUS: attach despite a same-width stored/configured model-id mismatch.
        #[arg(long)]
        allow_embedding_mismatch: bool,
    },
    /// Release a soft lock previously taken with reserve. On the CLI a prior reserve already ended when that process exited.
    Release {
        /// Session this process writes (acquires the single-writer lease).
        #[arg(
            long,
            help = "Session this process writes (acquires the single-writer lease)."
        )]
        session: String,
        /// Agent identity the soft lock was taken as.
        #[arg(long, help = "Agent identity the soft lock was taken as.")]
        agent: String,
        /// Node to release, as a UUID string.
        #[arg(long, help = "Node to release, as a UUID string.")]
        node: String,
        /// DANGEROUS: attach despite a same-width stored/configured model-id mismatch.
        #[arg(long)]
        allow_embedding_mismatch: bool,
    },
    /// Migrate a session to the configured embedder: re-embed EVERY concept into the live space and swap the session's contract atomically.
    ///
    /// Run with the NEW embedder configured (e.g. LAMBO_EMBEDDER=candle) after
    /// stopping the serve process that holds the session. Every concept is
    /// embedded BEFORE the graph is touched, and the vector rewrite plus
    /// contract swap flush as ONE transaction, fenced by the writer lease — a
    /// crash before it leaves the old contract and old vectors together, which
    /// is consistent. The embedder canary is pinned again after that flush and
    /// before the lease is released (a separate store call); exit 1 if the
    /// lease was lost in between. Refuses --allow-embedding-mismatch: this
    /// verb IS the migration; the relabel override would leave old-space
    /// vectors behind.
    ReEmbed {
        /// Session this process writes (acquires the single-writer lease).
        #[arg(
            long,
            help = "Session this process writes (acquires the single-writer lease)."
        )]
        session: String,
        /// Agent identity this migration writes as.
        #[arg(long, help = "Agent identity this migration writes as.")]
        agent: String,
        /// REFUSED: re-embed is itself the migration; pairing it with the relabel override is contradictory and the flag exists only so the clap shape mirrors the other writers.
        #[arg(long)]
        allow_embedding_mismatch: bool,
        /// Backfill only: embed the concepts that have NO vector, leave every existing vector and the session contract untouched. This is the repair path for a session that accumulated NULL vectors inside its own current space, which the default migration refuses to touch.
        #[arg(long)]
        missing_only: bool,
        /// Full migration only: null the vector of every image concept instead of refusing on it. An image vector cannot be recomputed from its caption; each image concept keeps its caption and source, and deriving the same image again under the new embedder restores its vector.
        #[arg(long)]
        drop_image_vectors: bool,
        /// Full rewrite of a session that already carries the live embedding contract: re-embed every text concept in place, keep the contract, and pin the canary again. This is the repair for an embedder canary drift (the same contract name, different vectors). Refused unless the session carries the live contract and holds a vector; a plain re-embed refuses such a session.
        #[arg(long)]
        rewrite_same_contract: bool,
        /// Full rewrite only: allow replacing the store's canary pin for the live contract when the live embedder does not reproduce it (it drifted, or the check could not run). Other sessions in the store under that contract keep vectors from the pinned embedder, and after the re-pin the canary no longer flags them. A check that could not run is usually transient: retry first, and pass this only for a pin known to be from another build. A usage error under [embedder] canary = "off", which neither checks nor pins.
        #[arg(long)]
        repin_canary: bool,
    },
}

/// Session planning (read-only) and the offline split it feeds (#33).
#[derive(Debug, Subcommand)]
enum SessionAction {
    /// Classify a copied standalone SQLite backup or exported GraphSnapshot.
    Classify {
        /// Source session id; must match the snapshot.
        #[arg(long)]
        session: String,
        /// Copied, completed standalone backup; never a live writer database.
        #[arg(
            long,
            conflicts_with = "snapshot",
            required_unless_present = "snapshot"
        )]
        database: Option<PathBuf>,
        /// Complete exported GraphSnapshot JSON instead of a database.
        #[arg(
            long,
            conflicts_with = "database",
            required_unless_present = "database"
        )]
        snapshot: Option<PathBuf>,
        /// Project classification rules in TOML or JSON.
        #[arg(long)]
        rules: PathBuf,
        /// Explicit operator-supplied complete JSONL labels (v2 shape).
        #[arg(long)]
        reviewed_assignments: Option<PathBuf>,
        /// Operator corrections as JSONL; never silently accepts foreign ids.
        #[arg(long)]
        overrides: Option<PathBuf>,
        /// New private plan file. Existing files are never overwritten.
        #[arg(long)]
        output: PathBuf,
    },
    /// Write a validated classification plan's target sessions into a new offline SQLite file.
    Split {
        /// Source session id; must match the plan and the snapshot.
        #[arg(long)]
        session: String,
        /// The same copied, completed standalone backup the plan was made from.
        #[arg(
            long,
            conflicts_with = "snapshot",
            required_unless_present = "snapshot"
        )]
        database: Option<PathBuf>,
        /// The same exported GraphSnapshot JSON the plan was made from.
        #[arg(
            long,
            conflicts_with = "database",
            required_unless_present = "database"
        )]
        snapshot: Option<PathBuf>,
        /// Classification plan from `lambo session classify`.
        #[arg(long)]
        plan: PathBuf,
        /// The rules file the plan was classified with; the plan must reproduce from it.
        #[arg(long)]
        rules: PathBuf,
        /// The reviewed labels the plan imported, when it imported any.
        #[arg(long)]
        reviewed_assignments: Option<PathBuf>,
        /// The overrides file the plan was made with; required when the plan carries overrides.
        #[arg(long)]
        overrides: Option<PathBuf>,
        /// Destination SQLite file: new, or this same split's earlier output to resume and verify.
        #[arg(long)]
        output_database: PathBuf,
        /// New private JSON report (accounting, edge ledger, id maps); never overwritten.
        #[arg(long)]
        report: PathBuf,
        /// Build, validate and report the split without creating or opening the destination.
        #[arg(long)]
        dry_run: bool,
    },
    /// Compare recall before and after a split (plain recall on the source, layered recall per project) and write a private report. Needs --config, the serving lambo.toml: a SQLite [store] (parsed, never opened) with no [recall] tier, [embedder], [daemon] and [serve]. Measures SQLite-holder behaviour.
    Verify {
        /// Source session id; must match the plan and the snapshot.
        #[arg(long)]
        session: String,
        /// The same copied, completed standalone backup the split was made from.
        #[arg(
            long,
            conflicts_with = "snapshot",
            required_unless_present = "snapshot"
        )]
        database: Option<PathBuf>,
        /// The same exported GraphSnapshot JSON the split was made from.
        #[arg(
            long,
            conflicts_with = "database",
            required_unless_present = "database"
        )]
        snapshot: Option<PathBuf>,
        /// The classification plan the split was made from.
        #[arg(long)]
        plan: PathBuf,
        /// The split's output SQLite file (`session split --output-database`), opened read-only.
        #[arg(long)]
        split_database: PathBuf,
        /// Query set in TOML or JSON: a [queries] table of project = [queries].
        #[arg(long)]
        queries: PathBuf,
        /// New private JSON report (per-query hits, ids, rank shifts); never overwritten.
        #[arg(long)]
        report: PathBuf,
        /// Hits per recall, and the k of recall@k (default: the config's default_top_k).
        #[arg(long)]
        top_k: Option<usize>,
        /// Token budget per recall (default: the config's default_max_tokens).
        #[arg(long)]
        max_tokens: Option<usize>,
        /// Traversal depth per recall (default: the config's default_traversal_depth).
        #[arg(long)]
        traversal_depth: Option<usize>,
        /// Detector clock, RFC 3339 (default: the newest row in the source), so reruns match.
        #[arg(long, value_name = "RFC3339")]
        at: Option<String>,
        /// A session that appears only as counts in the report and summary, never by id; it cannot be queried or read as a layer. Repeatable (e.g. an excluded project).
        #[arg(long, value_name = "SESSION")]
        aggregate_only: Vec<String>,
    },
}

/// Durable-name operator tools (#146). Every operation previews by default.
#[derive(Debug, Subcommand)]
enum NamesAction {
    /// Import surviving synonyms and repair the aliases in a reviewed full-ID map. Preview first; apply needs its source_epoch.
    Migrate {
        /// Session whose existing names and reviewed aliases will be upgraded.
        #[arg(long)]
        session: String,
        /// Reviewed alias-id target-id pairs, one per line; # starts a comment.
        #[arg(long, value_name = "PATH")]
        map: Option<PathBuf>,
        /// Apply the whole upgrade in one transaction under the writer lease.
        #[arg(long, requires = "expect_epoch")]
        apply: bool,
        /// source_epoch from the reviewed preview; a changed session is refused.
        #[arg(long, value_name = "EPOCH")]
        expect_epoch: Option<u64>,
    },
    /// Attach a durable name to an existing concept's full UUID, without re-embedding it. Preview first; apply needs its source_epoch.
    Assign {
        /// Session containing the concept to name.
        #[arg(long)]
        session: String,
        /// Durable name to bind to the existing concept.
        #[arg(long)]
        name: String,
        /// Full UUID of the existing concept to name.
        #[arg(long, value_name = "UUID")]
        target: String,
        /// Apply the assignment under the session writer lease.
        #[arg(long, requires = "expect_epoch")]
        apply: bool,
        /// Source epoch from the reviewed preview.
        #[arg(long, value_name = "EPOCH")]
        expect_epoch: Option<u64>,
    },
}

/// `lambo canon` actions (#36 PR 5).
#[derive(Debug, Subcommand)]
enum CanonAction {
    /// Run the canonization evaluator to its fixed point on an in-memory copy of a session and report per-stage gate failures, new Candidates, Venerables and Canonicals, the concepts one gate away and the run's invariants. Nothing is persisted.
    DryRun {
        /// The SQLite store file to read. It is copied byte for byte into a private scratch directory and only the copy is opened (read-only); the input is hashed before and after.
        #[arg(
            long,
            value_name = "PATH",
            help = "The SQLite store file to read. It is copied byte for byte into a private scratch directory and only the copy is opened (read-only); the input is hashed before and after."
        )]
        store: PathBuf,
        /// Session to evaluate.
        #[arg(long, help = "Session to evaluate.")]
        session: String,
        /// Promotion policy to run: swarm, solo or both.
        #[arg(
            long,
            default_value = "both",
            help = "Promotion policy to run: swarm, solo or both."
        )]
        policy: String,
        /// Evaluation clock for the first cycle, RFC 3339 (default: now). To compare runs, pin it at or after the newest row in the store (the backup's time): rows dated after the clock would be left out, so a clock earlier than the data fails the clock_after_the_data invariant (exit 1).
        #[arg(
            long,
            value_name = "RFC3339",
            help = "Evaluation clock for the first cycle, RFC 3339 (default: now). To compare runs, pin it at or after the newest row in the store (the backup's time): rows dated after the clock would be left out, so a clock earlier than the data fails the clock_after_the_data invariant (exit 1)."
        )]
        at: Option<String>,
        /// Print the report as JSON.
        #[arg(long, help = "Print the report as JSON.")]
        json: bool,
        /// Fewest consecutive empty cycles that end a run. More are needed when the Stage 2 or Stage 3 queue takes longer to go round once at the batch size, and the count pauses (resets) while any re-promotion cooldown is running.
        #[arg(long, default_value_t = lambo::canon::dry_run_defaults::DEFAULT_MIN_QUIET, help = "Fewest consecutive empty cycles that end a run. More are needed when the Stage 2 or Stage 3 queue takes longer to go round once at the batch size, and the count pauses (resets) while any re-promotion cooldown is running.")]
        quiet: usize,
        /// Safety limit on cycles; reaching it fails the fixed_point invariant.
        #[arg(long, default_value_t = lambo::canon::dry_run_defaults::DEFAULT_MAX_CYCLES, help = "Safety limit on cycles; reaching it fails the fixed_point invariant.")]
        max_cycles: usize,
        /// Ids listed per list.
        #[arg(long, default_value_t = lambo::canon::dry_run_defaults::DEFAULT_TOP, help = "Ids listed per list.")]
        top: usize,
        /// Raise every survival count below 3 to 3 first: the state after three GC sweeps. The dry run runs no GC, so without it a concept short of three sweeps stays short; use it to see what Swarm would admit once survival no longer binds.
        #[arg(
            long,
            help = "Raise every survival count below 3 to 3 first: the state after three GC sweeps. The dry run runs no GC, so without it a concept short of three sweeps stays short; use it to see what Swarm would admit once survival no longer binds."
        )]
        assume_survived: bool,
        /// Run with canonization_supersede on (#20): supersession first in every cycle, and the Stage 3 hold. Off by default, as in lambo.toml; the dry run reads no lambo.toml, so pass it to match a writer that has it on.
        #[arg(
            long,
            help = "Run with canonization_supersede on (#20): supersession first in every cycle, and the Stage 3 hold. Off by default, as in lambo.toml; the dry run reads no lambo.toml, so pass it to match a writer that has it on."
        )]
        supersede: bool,
        /// Directory the private copy goes under (default: the system temp directory). Removed afterwards.
        #[arg(
            long,
            value_name = "DIR",
            help = "Directory the private copy goes under (default: the system temp directory). Removed afterwards."
        )]
        scratch: Option<PathBuf>,
        /// A concept to report by id at the start and the stop, whatever its state: a full node id or an 8-character short id. Repeatable.
        #[arg(
            long,
            value_name = "ID",
            help = "A concept to report by id at the start and the stop, whatever its state: a full node id or an 8-character short id. Repeatable."
        )]
        watch: Vec<String>,
        /// An earlier `canon dry-run --json` report to compare with.
        #[arg(
            long,
            value_name = "PATH",
            help = "An earlier `canon dry-run --json` report to compare with."
        )]
        baseline: Option<PathBuf>,
    },
    /// Preview the alias backfill: move citations of short names to the ruling each names, on an in-memory copy, and report what the dry run would do differently. Nothing is applied.
    AliasPreview {
        /// The SQLite store file to read. It is copied byte for byte into a private scratch directory and only the copy is opened (read-only); the input is hashed before and after.
        #[arg(
            long,
            value_name = "PATH",
            help = "The SQLite store file to read. It is copied byte for byte into a private scratch directory and only the copy is opened (read-only); the input is hashed before and after."
        )]
        store: PathBuf,
        /// Session to evaluate.
        #[arg(long, help = "Session to evaluate.")]
        session: String,
        /// Promotion policy to run: swarm, solo or both.
        #[arg(
            long,
            default_value = "both",
            help = "Promotion policy to run: swarm, solo or both."
        )]
        policy: String,
        /// Evaluation clock for the first cycle, RFC 3339 (default: now). To compare runs, pin it at or after the newest row in the store (the backup's time): rows dated after the clock would be left out, so a clock earlier than the data fails the clock_after_the_data invariant (exit 1).
        #[arg(
            long,
            value_name = "RFC3339",
            help = "Evaluation clock for the first cycle, RFC 3339 (default: now). To compare runs, pin it at or after the newest row in the store (the backup's time): rows dated after the clock would be left out, so a clock earlier than the data fails the clock_after_the_data invariant (exit 1)."
        )]
        at: Option<String>,
        /// Print the report as JSON.
        #[arg(long, help = "Print the report as JSON.")]
        json: bool,
        /// Fewest consecutive empty cycles that end a run. More are needed when the Stage 2 or Stage 3 queue takes longer to go round once at the batch size, and the count pauses (resets) while any re-promotion cooldown is running.
        #[arg(long, default_value_t = lambo::canon::dry_run_defaults::DEFAULT_MIN_QUIET, help = "Fewest consecutive empty cycles that end a run. More are needed when the Stage 2 or Stage 3 queue takes longer to go round once at the batch size, and the count pauses (resets) while any re-promotion cooldown is running.")]
        quiet: usize,
        /// Safety limit on cycles; reaching it fails the fixed_point invariant.
        #[arg(long, default_value_t = lambo::canon::dry_run_defaults::DEFAULT_MAX_CYCLES, help = "Safety limit on cycles; reaching it fails the fixed_point invariant.")]
        max_cycles: usize,
        /// Ids listed per list.
        #[arg(long, default_value_t = lambo::canon::dry_run_defaults::DEFAULT_TOP, help = "Ids listed per list.")]
        top: usize,
        /// Raise every survival count below 3 to 3 first: the state after three GC sweeps. The dry run runs no GC, so without it a concept short of three sweeps stays short; use it to see what Swarm would admit once survival no longer binds.
        #[arg(
            long,
            help = "Raise every survival count below 3 to 3 first: the state after three GC sweeps. The dry run runs no GC, so without it a concept short of three sweeps stays short; use it to see what Swarm would admit once survival no longer binds."
        )]
        assume_survived: bool,
        /// Run with canonization_supersede on (#20): supersession first in every cycle, and the Stage 3 hold. Off by default, as in lambo.toml; the dry run reads no lambo.toml, so pass it to match a writer that has it on.
        #[arg(
            long,
            help = "Run with canonization_supersede on (#20): supersession first in every cycle, and the Stage 3 hold. Off by default, as in lambo.toml; the dry run reads no lambo.toml, so pass it to match a writer that has it on."
        )]
        supersede: bool,
        /// Directory the private copy goes under (default: the system temp directory). Removed afterwards.
        #[arg(
            long,
            value_name = "DIR",
            help = "Directory the private copy goes under (default: the system temp directory). Removed afterwards."
        )]
        scratch: Option<PathBuf>,
        /// A concept to report by id at the start and the stop, whatever its state: a full node id or an 8-character short id. Repeatable.
        #[arg(
            long,
            value_name = "ID",
            help = "A concept to report by id at the start and the stop, whatever its state: a full node id or an 8-character short id. Repeatable."
        )]
        watch: Vec<String>,
        /// A reviewed map: one `alias-id ruling-id` pair per line (full or 8-hex ids, `#` comments). Without it, the leading-phrase rule proposes the pairs.
        #[arg(
            long,
            value_name = "PATH",
            help = "A reviewed map: one `alias-id ruling-id` pair per line (full or 8-hex ids, `#` comments). Without it, the leading-phrase rule proposes the pairs."
        )]
        map: Option<PathBuf>,
        /// Suggest near-duplicate pairs instead (#178): concepts whose folded text has a character 3-gram Jaccard of at least --jaccard, or whose vectors have a cosine of at least --cosine, and that pass every guard (same digit runs, same identifier tokens, same type unless the text is identical, no Contradicts edge, not Canonical). Suggestions only: nothing is applied.
        #[arg(
            long,
            conflicts_with = "map",
            help = "Suggest near-duplicate pairs instead (#178): concepts whose folded text has a character 3-gram Jaccard of at least --jaccard, or whose vectors have a cosine of at least --cosine, and that pass every guard (same digit runs, same identifier tokens, same type unless the text is identical, no Contradicts edge, not Canonical). Suggestions only: nothing is applied."
        )]
        similar: bool,
        /// With --similar: the exact 3-gram Jaccard floor.
        #[arg(long, value_name = "F", default_value_t = lambo::canon::similar::DEFAULT_JACCARD, requires = "similar", help = "With --similar: the exact 3-gram Jaccard floor.")]
        jaccard: f64,
        /// With --similar: folded characters a concept needs for the lexical source.
        #[arg(long, value_name = "N", default_value_t = lambo::canon::similar::DEFAULT_MIN_CHARS, requires = "similar", help = "With --similar: folded characters a concept needs for the lexical source.")]
        min_chars: usize,
        /// With --similar: the cosine floor for vector pairs. Defaults to the default semantic_match_threshold; the preview reads no lambo.toml, so pass yours.
        #[arg(long, value_name = "F", default_value_t = lambo::graph::hybrid::SEMANTIC_MATCH_THRESHOLD_DEFAULT, requires = "similar", help = "With --similar: the cosine floor for vector pairs. Defaults to the default semantic_match_threshold; the preview reads no lambo.toml, so pass yours.")]
        cosine: f64,
        /// With --similar: no vector pairs, text only.
        #[arg(
            long,
            requires = "similar",
            help = "With --similar: no vector pairs, text only."
        )]
        no_vectors: bool,
        /// With --similar: also suggest pairs where a concept is Canonical.
        #[arg(
            long,
            requires = "similar",
            help = "With --similar: also suggest pairs where a concept is Canonical."
        )]
        include_canonical: bool,
        /// With --similar: recorded decisions, one `accept <alias-id> <ruling-id>` or `reject <id> <id>` per line (full or 8-hex ids, `#` comments). Accepted pairs are previewed as reviewed pairs; neither kind is suggested again.
        #[arg(
            long,
            value_name = "PATH",
            requires = "similar",
            help = "With --similar: recorded decisions, one `accept <alias-id> <ruling-id>` or `reject <id> <id>` per line (full or 8-hex ids, `#` comments). Accepted pairs are previewed as reviewed pairs; neither kind is suggested again."
        )]
        overrides: Option<PathBuf>,
        /// With --similar: at most this many suggestions, strongest first.
        #[arg(long, value_name = "N", default_value_t = lambo::canon::similar::DEFAULT_MAX_PAIRS, requires = "similar", help = "With --similar: at most this many suggestions, strongest first.")]
        max_pairs: usize,
        /// Also print both full dry runs per policy.
        #[arg(long, help = "Also print both full dry runs per policy.")]
        verbose: bool,
    },
    /// Report the pairs of an existing session the suspected-supersession trigger would flag (#198): two Logic, Constraint or Observation concepts of one type whose stored vectors are at or above --cosine, whose identifiers differ, and whose texts differ in one value after the predicate. Prints ids, short texts, cosine and direction (newer -> older). Reads a private copy and writes nothing, unless --apply.
    Suspected {
        /// The SQLite store file. Without --apply it is copied byte for byte into a private scratch directory and only the copy is opened (read-only); with --apply the file itself is opened and the session's lease taken.
        #[arg(
            long,
            value_name = "PATH",
            help = "The SQLite store file. Without --apply it is copied byte for byte into a private scratch directory and only the copy is opened (read-only); with --apply the file itself is opened and the session's lease taken."
        )]
        store: PathBuf,
        /// Session to scan.
        #[arg(long, help = "Session to scan.")]
        session: String,
        /// The cosine floor. Defaults to the merge threshold the session's embedding contract calibrates to, else the default semantic_match_threshold; the command reads no lambo.toml, so pass yours.
        #[arg(
            long,
            value_name = "F",
            help = "The cosine floor. Defaults to the merge threshold the session's embedding contract calibrates to, else the default semantic_match_threshold; the command reads no lambo.toml, so pass yours."
        )]
        cosine: Option<f64>,
        /// Record every pair not yet recorded as a SuspectedSupersedes edge, in one flush under the session's lease (refused while a writer holds it).
        #[arg(
            long,
            help = "Record every pair not yet recorded as a SuspectedSupersedes edge, in one flush under the session's lease (refused while a writer holds it)."
        )]
        apply: bool,
        /// Print the report as JSON.
        #[arg(long, help = "Print the report as JSON.")]
        json: bool,
        /// Directory the private copy goes under (default: the system temp directory). Removed afterwards.
        #[arg(
            long,
            value_name = "DIR",
            help = "Directory the private copy goes under (default: the system temp directory). Removed afterwards."
        )]
        scratch: Option<PathBuf>,
    },
}

/// `lambo recall-index` actions.
#[derive(Debug, Subcommand)]
enum RecallIndexAction {
    /// Rebuild one session's recall index from the durable store: re-index every stored vector and drop documents the store no longer has. Takes the session's lease, so it is refused while a writer holds the session. Prints one JSON report.
    Backfill {
        /// Session to rebuild.
        #[arg(long, help = "Session to rebuild.")]
        session: String,
    },
}

impl Commands {
    fn name(&self) -> &'static str {
        match self {
            Self::Session { .. } => "session",
            Self::Serve { .. } => "serve",
            Self::ServeWeb { .. } => "serve-web",
            Self::Demo { .. } => "demo",
            Self::Recall { .. } => "recall",
            Self::Embed { .. } => "embed",
            Self::Saints { .. } => "saints",
            Self::Inspect { .. } => "inspect",
            Self::Stats { .. } => "stats",
            Self::Provision { .. } => "provision",
            Self::EraseSession { .. } => "erase-session",
            Self::RecallIndex { .. } => "recall-index",
            Self::Names { .. } => "names",
            Self::Canon { .. } => "canon",
            Self::Derive { .. } => "derive",
            Self::DeriveImage { .. } => "derive-image",
            Self::RecordAction { .. } => "record-action",
            Self::Reserve { .. } => "reserve",
            Self::Release { .. } => "release",
            Self::ReEmbed { .. } => "re-embed",
        }
    }

    fn needs_embedder(&self) -> bool {
        !matches!(
            self,
            Self::Session { .. }
                | Self::Provision { .. }
                | Self::Canon { .. }
                | Self::EraseSession { .. }
                | Self::RecallIndex { .. }
                | Self::Names { .. }
                | Self::Saints { .. }
                | Self::Inspect { .. }
                | Self::Stats { .. }
        )
    }

    fn allow_embedding_mismatch(&self) -> bool {
        match self {
            Self::Serve {
                allow_embedding_mismatch,
                ..
            }
            | Self::Demo {
                allow_embedding_mismatch,
                ..
            }
            | Self::Derive {
                allow_embedding_mismatch,
                ..
            }
            | Self::DeriveImage {
                allow_embedding_mismatch,
                ..
            }
            | Self::RecordAction {
                allow_embedding_mismatch,
                ..
            }
            | Self::Reserve {
                allow_embedding_mismatch,
                ..
            }
            | Self::Release {
                allow_embedding_mismatch,
                ..
            }
            | Self::ReEmbed {
                allow_embedding_mismatch,
                ..
            } => *allow_embedding_mismatch,
            _ => false,
        }
    }
}

/// Single construction site for store + embedder (commands reuse this, never rebuild).
enum Resolved {
    Classification(lambo::resolve::ClassificationSource),
    Split(Box<lambo::resolve::SplitIo>),
    Verify(Box<lambo::resolve::VerifyIo>),
    Full(Box<ResolvedBackends>),
    EmbedderOnly(ResolvedEmbedder),
    StoreOnly {
        store: Box<dyn GraphStore>,
        kind: StoreKind,
        /// The resolved `store.dsn` (file overlaid with the kind's DSN
        /// environment variable). `provision`'s Cockroach arm hands it to
        /// `scripts/provision.sh` so the config file, not the ambient
        /// environment, names the cluster that receives the DDL.
        dsn: Option<String>,
        /// The promotion policy `lambo.toml` and `LAMBO_PROMOTION_POLICY`
        /// select, which `inspect` explains the focus's next canonization
        /// hop under (#36 PR 3). A reader resolves its own, like `serve-web`.
        promotion_policy: lambo::canon::PromotionPolicy,
        /// `lambo.toml`'s `canonization_supersede`, so `inspect` explains
        /// the Stage 3 hold a writer with it on applies (#20).
        supersede: bool,
    },
}

fn resolve_for_command(
    cmd: &Commands,
    config: Option<&std::path::Path>,
    loaded: Option<LamboFile>,
) -> Result<Resolved, String> {
    if matches!(cmd, Commands::Embed { .. }) {
        return resolve_embedder_only(config)
            .map(Resolved::EmbedderOnly)
            .map_err(|e| e.to_string());
    }
    if let Commands::Session {
        action:
            SessionAction::Split {
                database,
                snapshot,
                output_database,
                dry_run,
                ..
            },
    } = cmd
    {
        if config.is_some() {
            return Err(
                "session split uses explicit source, plan and output inputs; --config is not \
                 supported"
                    .into(),
            );
        }
        return lambo::resolve::resolve_split_io(
            database.as_deref(),
            snapshot.as_deref(),
            output_database,
            *dry_run,
        )
        .map(|io| Resolved::Split(Box::new(io)))
        .map_err(|e| e.to_string());
    }
    if let Commands::Session {
        action:
            SessionAction::Verify {
                database,
                snapshot,
                split_database,
                ..
            },
    } = cmd
    {
        let Some(config) = config else {
            return Err(
                "session verify needs --config naming the lambo.toml whose [embedder], [daemon] \
                 and [serve] layers it replays ([store] is never opened)"
                    .into(),
            );
        };
        return lambo::resolve::resolve_verify_io(
            config,
            database.as_deref(),
            snapshot.as_deref(),
            split_database,
        )
        .map(|io| Resolved::Verify(Box::new(io)))
        .map_err(|e| e.to_string());
    }
    if let Commands::Session {
        action: SessionAction::Classify {
            database, snapshot, ..
        },
    } = cmd
    {
        if config.is_some() {
            return Err(
                "session classify uses explicit source/rules inputs; --config is not supported"
                    .into(),
            );
        }
        return lambo::resolve::resolve_classification_source(
            database.as_deref(),
            snapshot.as_deref(),
        )
        .map(Resolved::Classification)
        .map_err(|e| e.to_string());
    }
    if cmd.needs_embedder() {
        // `serve` reads `lambo.toml` once, in `serve_preflight`, and hands
        // the file down; every other writer loads it here.
        let r = match loaded {
            Some(file) => resolve_backends(file),
            None => resolve_from_config_path(config),
        }
        .map_err(|e| e.to_string())?;
        Ok(Resolved::Full(Box::new(r)))
    } else {
        // Kind comes from the same file resolve_store_only reads; the store is
        // still constructed exactly once.
        let file = LamboFile::load_resolved(config).map_err(|e| e.to_string())?;
        let kind = file.store.kind;
        let dsn = file.store.dsn.clone();
        let promotion_policy = file.promotion_policy.unwrap_or_default();
        let supersede = file.canonization_supersede.unwrap_or_default();
        let store = if matches!(cmd, Commands::Stats { store: true, .. }) {
            lambo::resolve::resolve_store_only_read_only(config)
        } else {
            resolve_store_only(config)
        }
        .map_err(|e| e.to_string())?;
        Ok(Resolved::StoreOnly {
            store,
            kind,
            dsn,
            promotion_policy,
            supersede,
        })
    }
}

/// The `lambo serve` flags [`serve_preflight`] checks.
struct ServeFlags<'a> {
    session: &'a [String],
    transport: &'a str,
    auth_token: Option<AuthTokenArg>,
    bind: std::net::IpAddr,
    ledger: Option<&'a std::path::Path>,
    ledger_heartbeat: Option<u64>,
    feedback: Option<&'a std::path::Path>,
}

/// What `lambo serve` decided before any backend or embedder is built: the
/// transport, the pinned sessions, and the one read of `lambo.toml`, which
/// the backend resolve then consumes.
struct ServePlan {
    transport: Transport,
    pinned: PinnedSessions,
    file: LamboFile,
    /// The legacy token, `LAMBO_AUTH_TOKEN` over `--auth-token`.
    auth_token: Option<lambo::mcp::SecretToken>,
    /// The resolved `[[serve.credential]]` entries (#32 PR 5); HTTP only.
    credentials: Vec<lambo::config::ServeCredential>,
    /// The `[serve]` bounds on attached sessions (#32 PR 6), read here
    /// because `file` is handed to the resolve before the serve starts.
    bounds: lambo::mcp::SessionBounds,
    /// Each pinned session's layer stack (#33 PR 3); empty over stdio.
    layers: lambo::config::ServeLayers,
}

/// `lambo serve`'s checks that need no backend (#32 PR 4), run before the
/// resolve so a usage error costs no model load: the transport, the stdio
/// session rule, the ledger flags and the bind (#316), one file for the
/// ledger and the recall feedback (#380), the pinned sessions over HTTP, the
/// credentials (#32 PR 5) and the `[serve]` notice. `Err`
/// carries the exit code; the message is already printed. Every refusal is
/// a usage error (exit 2) except an unreadable file and an undecidable
/// `[[serve.projects]]` map (exit 1). `lambo::mcp::serve` runs the ledger
/// and bind checks again for library callers; for the CLI they never
/// refuse there (`formal/LamboProofs/Resolve/Serve.lean`,
/// `preflight_ok_start_allowed`). It runs the one-file check again too, over
/// the file system as it is by then.
fn serve_preflight(
    flags: ServeFlags<'_>,
    config: Option<&std::path::Path>,
) -> Result<ServePlan, ExitCode> {
    let ServeFlags {
        session,
        transport,
        auth_token,
        bind,
        ledger,
        ledger_heartbeat,
        feedback,
    } = flags;
    // Diagnostics to stderr, before anything can log: under
    // `--transport stdio`, stdout is the JSON-RPC channel and one stray
    // line on it corrupts the framing.
    lambo::mcp::init_tracing();
    let transport = match transport.parse::<Transport>() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("lambo serve: {e}");
            return Err(ExitCode::from(2));
        }
    };
    // `--auth-token` is checked only where it is used, HTTP (#32 PR 5), and
    // before the file is read, as clap checked it before.
    let auth_token = if transport == Transport::Http {
        http_auth_token_flag(auth_token)?
    } else {
        None
    };
    // A usage error is reported before the file is read, so a stdio serve
    // given several `--session`s exits 2 whatever state the file is in
    // (#32 PR 8).
    if transport == Transport::Stdio && session.len() > 1 {
        return Err(too_many_stdio_sessions(session.len()));
    }
    // #316: `--ledger-heartbeat` without `--ledger`, or zero, is a usage
    // error too, so it is refused before the file is read, with the words
    // `serve` uses for a library caller.
    if let Err(e) =
        lambo::mcp::check_ledger(ledger, ledger_heartbeat.map(std::time::Duration::from_secs))
    {
        eprintln!("lambo serve: {e}");
        return Err(ExitCode::from(2));
    }
    // #380: one file for the call ledger and the recall feedback events is a
    // usage error as well.
    if let Err(e) = lambo::mcp::check_log_files(ledger, feedback) {
        eprintln!("lambo serve: {e}");
        return Err(ExitCode::from(2));
    }
    let file = match LamboFile::load_resolved(config) {
        Ok(file) => file,
        Err(e) => {
            eprintln!("lambo serve: failed to build backends: {e}");
            return Err(ExitCode::FAILURE);
        }
    };
    // Stdio: the one session, from `--session` or the file (#32 PR 8).
    let stdio_selected;
    let session = if transport == Transport::Stdio {
        stdio_selected = stdio_session(session, &file.serve)?;
        std::slice::from_ref(&stdio_selected)
    } else {
        session
    };
    // Stdio: the one session chosen above. HTTP: the ordered union of
    // `--session` and `[serve] sessions`. Either way checked against `serve`'s own
    // rules (every name addressable by URL once more than one is pinned),
    // here, before any backend is built (#32).
    let pinned = match lambo::mcp::pin_sessions(session, &file.serve, transport) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("lambo serve: {e}");
            return Err(ExitCode::from(2));
        }
    };
    // #33 PR 3: the layer stacks over HTTP, every layer and layered session
    // pinned, refused here before any backend is built. A stdio serve's
    // stack is only planned: it is served unlayered, and `serve` says so
    // once, if (and only if) it becomes the holder.
    let layers = match lambo::mcp::plan_layers(&file.serve, &pinned.sessions, transport) {
        Ok(layers) => layers,
        Err(e) => {
            eprintln!("lambo serve: {e}");
            return Err(ExitCode::from(2));
        }
    };
    // Env beats flag, resolved before any of it reaches a log line.
    // A set-but-empty LAMBO_AUTH_TOKEN is a usage error, not a silent
    // fallback to the flag. HTTP only (#32 PR 5): a stdio serve
    // authenticates nobody and ignores the token, so a stray exported one
    // it would refuse must not stop it from starting.
    let auth_token = if transport == Transport::Http {
        match lambo::mcp::resolve_auth_token(auth_token) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("lambo serve: {e}");
                return Err(ExitCode::from(2));
            }
        }
    } else {
        None
    };
    // #32 PR 5: `[[serve.credential]]` tokens, read from their variables
    // here so an unset one costs no model load. HTTP only: a stdio serve
    // authenticates nobody (its client owns the process), so a stdio client
    // sharing this lambo.toml does not need the HTTP serve's secrets.
    let credentials = if transport == Transport::Http {
        match file.serve.resolve_credentials().and_then(|creds| {
            lambo::mcp::check_serve_credentials(auth_token.as_ref(), &creds).map(|()| creds)
        }) {
            Ok(creds) => creds,
            Err(e) => {
                eprintln!("lambo serve: {e}");
                return Err(ExitCode::from(2));
            }
        }
    } else {
        Vec::new()
    };
    // #316: an HTTP bind beyond loopback needs a credential, the legacy
    // token or a `[[serve.credential]]`. Refused here, once both are
    // resolved, so it costs no backend build, and with the exit code of
    // every other credential refusal above.
    if let Err(e) = lambo::mcp::check_bind(transport, bind, auth_token.as_ref(), &credentials) {
        eprintln!("lambo serve: {e}");
        return Err(ExitCode::from(2));
    }
    // `[serve]`: the keys this serve does not enforce yet are named once
    // (#32 PR 1); never a value.
    file.serve.warn_if_unenforced(transport == Transport::Stdio);
    let bounds = lambo::mcp::SessionBounds::from_config(&file.serve);
    Ok(ServePlan {
        transport,
        pinned,
        bounds,
        file,
        auth_token,
        credentials,
        layers,
    })
}

/// The one session a stdio serve owns (#32 PR 8): its `--session`, else
/// the `[[serve.projects]]` entry covering the working directory, else
/// `[serve] default_session`, chosen from the file `serve_preflight` already
/// read, before any backend is built.
///
/// More than one `--session` is a usage error (exit 2). No session at all
/// is the clap missing-`--session` text with the resolver's hint (exit 2); a
/// map that cannot decide (two entries for one directory naming different
/// sessions) is a configuration error (exit 1). With `--session` given the
/// file and the working directory are not consulted and nothing is logged.
fn stdio_session(
    session: &[String],
    serve: &lambo::config::ServeConfig,
) -> Result<String, ExitCode> {
    match session {
        [one] => Ok(one.clone()),
        [] => {
            let selected = serve.select_stdio_session(None).map_err(|e| match e {
                lambo::config::SessionSelectionError::Missing(missing) => {
                    session_refusal(Some(&missing.hint()))
                }
                lambo::config::SessionSelectionError::Config(e) => {
                    eprintln!("lambo serve: {e}");
                    ExitCode::FAILURE
                }
            })?;
            log_session_source(&selected);
            Ok(selected.session)
        }
        many => Err(too_many_stdio_sessions(many.len())),
    }
}

/// The usage refusal for a stdio serve given `count` (more than one)
/// `--session`s. Printed here; exit 2.
fn too_many_stdio_sessions(count: usize) -> ExitCode {
    eprintln!(
        "lambo serve: --session was given {count} times, but a stdio serve owns exactly one \
         session; serve several sessions with --transport http"
    );
    ExitCode::from(2)
}

fn emit_stdout(out: &str) {
    print!("{out}");
    if !out.ends_with('\n') {
        println!();
    }
}

/// `lambo canon <action>`: print the report, exit 1 when an invariant
/// failed, 2 on a usage error.
fn run_canon(action: CanonAction) -> ExitCode {
    use lambo::cli::canon::{self, CommonArgs, PolicyChoice};
    #[allow(clippy::too_many_arguments)]
    fn common(
        store: PathBuf,
        session: String,
        policy: &str,
        at: Option<&str>,
        json: bool,
        quiet: usize,
        max_cycles: usize,
        top: usize,
        assume_survived: bool,
        scratch: Option<PathBuf>,
        watch: Vec<String>,
        supersede: bool,
    ) -> Result<CommonArgs, CliError> {
        Ok(CommonArgs {
            store,
            session,
            policy: PolicyChoice::parse(policy)?,
            at: at.map(canon::parse_at).transpose()?,
            json,
            quiet,
            max_cycles,
            top,
            assume_survived,
            scratch: scratch.as_deref().map(canon::check_scratch).transpose()?,
            watch,
            supersede,
        })
    }
    match action {
        CanonAction::DryRun {
            store,
            session,
            policy,
            at,
            json,
            quiet,
            max_cycles,
            top,
            assume_survived,
            supersede,
            scratch,
            watch,
            baseline,
        } => {
            let name = "canon dry-run";
            match common(
                store,
                session,
                &policy,
                at.as_deref(),
                json,
                quiet,
                max_cycles,
                top,
                assume_survived,
                scratch,
                watch,
                supersede,
            ) {
                Ok(common) => {
                    canon_exit(name, canon::dry_run(canon::DryRunArgs { common, baseline }))
                }
                Err(e) => {
                    eprintln!("lambo {name}: {e}");
                    ExitCode::from(e.exit_code())
                }
            }
        }
        CanonAction::AliasPreview {
            store,
            session,
            policy,
            at,
            json,
            quiet,
            max_cycles,
            top,
            assume_survived,
            supersede,
            scratch,
            watch,
            map,
            similar,
            jaccard,
            min_chars,
            cosine,
            no_vectors,
            include_canonical,
            overrides,
            max_pairs,
            verbose,
        } => {
            let name = "canon alias-preview";
            let similar = similar.then(|| canon::SimilarArgs {
                jaccard,
                min_chars,
                cosine: (!no_vectors).then_some(cosine),
                include_canonical,
                overrides,
                max_pairs,
            });
            match common(
                store,
                session,
                &policy,
                at.as_deref(),
                json,
                quiet,
                max_cycles,
                top,
                assume_survived,
                scratch,
                watch,
                supersede,
            ) {
                Ok(common) => canon_exit(
                    name,
                    canon::alias_preview(canon::AliasPreviewArgs {
                        common,
                        map,
                        similar,
                        verbose,
                    }),
                ),
                Err(e) => {
                    eprintln!("lambo {name}: {e}");
                    ExitCode::from(e.exit_code())
                }
            }
        }
        CanonAction::Suspected {
            store,
            session,
            cosine,
            apply,
            json,
            scratch,
        } => {
            let name = "canon suspected";
            match scratch.as_deref().map(canon::check_scratch).transpose() {
                Ok(scratch) => canon_exit(
                    name,
                    canon::suspected(canon::SuspectedArgs {
                        store,
                        session,
                        cosine,
                        apply,
                        json,
                        scratch,
                    }),
                ),
                Err(e) => {
                    eprintln!("lambo {name}: {e}");
                    ExitCode::from(e.exit_code())
                }
            }
        }
    }
}

/// Run one `lambo canon` future and map its outcome to an exit code.
fn canon_exit(
    name: &str,
    fut: impl std::future::Future<Output = Result<lambo::cli::canon::Outcome, CliError>>,
) -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("lambo {name}: failed to start tokio runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(fut);
    runtime.shutdown_background();
    match result {
        Ok(outcome) => {
            emit_stdout(&outcome.output);
            if outcome.ok {
                ExitCode::SUCCESS
            } else {
                eprintln!("lambo {name}: an invariant failed (see the report)");
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("lambo {name}: {e}");
            ExitCode::from(e.exit_code())
        }
    }
}

fn run_async(
    name: &str,
    fut: impl std::future::Future<Output = Result<String, CliError>>,
) -> ExitCode {
    run_async_result(name, fut, |out| emit_stdout(&out))
}

fn run_async_result<T>(
    name: &str,
    fut: impl std::future::Future<Output = Result<T, CliError>>,
    on_success: impl FnOnce(T),
) -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("lambo {name}: failed to start tokio runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(fut);
    // Write path spawns Memory tasks; readers may have sqlx pool tasks.
    runtime.shutdown_background();
    match result {
        Ok(out) => {
            on_success(out);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("lambo {name}: {e}");
            ExitCode::from(e.exit_code())
        }
    }
}

/// `--auth-token` as given, not yet checked, and never printable (its
/// [`Debug`] is redacted like [`lambo::mcp::SecretToken`]'s, since
/// `Commands` derives `Debug`).
///
/// Checked by [`http_auth_token_flag`] only for `--transport http` (#32 PR 5):
/// stdio ignores the flag, so a value no request could present must not stop
/// a stdio serve from starting.
#[derive(Clone)]
struct AuthTokenArg(std::ffi::OsString);

impl std::fmt::Debug for AuthTokenArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuthTokenArg(<redacted>)")
    }
}

/// `--auth-token`'s parser: takes the value as given. The check is
/// [`http_auth_token_flag`]'s, once the transport is known.
#[derive(Clone)]
struct AuthTokenArgParser;

impl clap::builder::TypedValueParser for AuthTokenArgParser {
    type Value = AuthTokenArg;

    fn parse_ref(
        &self,
        _cmd: &clap::Command,
        _arg: Option<&clap::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<Self::Value, clap::Error> {
        Ok(AuthTokenArg(value.to_owned()))
    }
}

/// `serve-web --auth-token`'s parser (#315): checks the token when clap
/// parses it, as `AuthToken: FromStr` did (`serve-web` is HTTP only, so no
/// transport waits to decide), but refuses through [`auth_token_refusal`],
/// so clap never adds the value to its error. The kind
/// (`ValueValidation`), hence the exit code (2), and the rule named are the
/// ones the `FromStr` parser gave.
#[derive(Clone)]
struct WebAuthTokenParser;

impl clap::builder::TypedValueParser for WebAuthTokenParser {
    type Value = lambo::cli::serve_web::AuthToken;

    fn parse_ref(
        &self,
        cmd: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &std::ffi::OsStr,
    ) -> Result<Self::Value, clap::Error> {
        check_auth_token(value).map_err(|why| {
            auth_token_refusal(cmd, arg, clap::error::ErrorKind::ValueValidation, &why)
        })
    }
}

/// An `--auth-token` value as a token of type `T`: UTF-8, then `T`'s own
/// rule (its `FromStr`, whose error names the rule and never the value).
/// Shared by `lambo serve` ([`http_auth_token_flag`]) and `lambo serve-web`
/// ([`WebAuthTokenParser`]) so the two cannot drift.
fn check_auth_token<T: std::str::FromStr<Err = String>>(
    raw: &std::ffi::OsStr,
) -> Result<T, String> {
    raw.to_str()
        .ok_or_else(|| "auth token is not valid UTF-8".to_string())?
        .parse()
}

/// The usage error for a refused `--auth-token` (#32, #315):
/// a clap error of `kind` on `cmd` that names the flag and the rule `why`,
/// never the value.
///
/// clap's own error for a rejected value repeats the value ("invalid value
/// '<it>' for ..."), and for a token with a stray trailing space that is the
/// secret on stderr. Both `--auth-token` refusals are built here instead;
/// `Resolve/Auth.lean` models the text as `render`'s `flagRefusal` and
/// `webFlagRefusal` (`web_flag_refusal_eq_serve`).
fn auth_token_refusal(
    cmd: &clap::Command,
    arg: Option<&clap::Arg>,
    kind: clap::error::ErrorKind,
    why: &str,
) -> clap::Error {
    let flag = arg.map_or_else(|| "--auth-token".to_string(), ToString::to_string);
    cmd.clone().error(
        kind,
        format!("invalid value for '{flag}': {why} (the value is not shown)"),
    )
}

/// `--auth-token` for an HTTP serve: [`lambo::mcp::SecretToken::new`], with
/// clap's usage error (exit 2) from [`auth_token_refusal`], which never
/// quotes the value. The error is printed here; [`http_auth_token_check`]
/// builds it.
fn http_auth_token_flag(
    flag: Option<AuthTokenArg>,
) -> Result<Option<lambo::mcp::SecretToken>, ExitCode> {
    http_auth_token_check(flag).map_err(|err| {
        let _ = err.print();
        ExitCode::from(2)
    })
}

/// [`http_auth_token_flag`]'s check, returning the error it prints.
fn http_auth_token_check(
    flag: Option<AuthTokenArg>,
) -> Result<Option<lambo::mcp::SecretToken>, clap::Error> {
    let Some(AuthTokenArg(raw)) = flag else {
        return Ok(None);
    };
    check_auth_token(&raw).map(Some).map_err(|why| {
        let mut command = Cli::command();
        command.build();
        let kind = clap::error::ErrorKind::InvalidValue;
        match command.find_subcommand("serve") {
            Some(serve) => {
                let flag = serve.get_arguments().find(|a| a.get_id() == "auth_token");
                auth_token_refusal(serve, flag, kind, &why)
            }
            None => auth_token_refusal(&command, None, kind, &why),
        }
    })
}

/// What a parse error shows in place of an argv element it would quote.
const ARGV_REDACTED: &str = "<redacted>";

/// The tip that replaces clap's suggestions on a redaction.
const ARGV_REDACTED_TIP: &str =
    "an argument after --auth-token is not shown (it may be part of the \
     token); check the arguments after it, and quote a token that contains a space";

/// clap's parse error with every argv element it quotes that may be part
/// of an `--auth-token` value replaced by [`ARGV_REDACTED`] (#315).
///
/// An unquoted token split by a space leaves its tail in argv, and a token
/// that starts with `-` is read as a flag (`--auth-token` takes no hyphen
/// values, so a flag after it is never silently the token); clap's
/// "unexpected argument '<it>' found", "invalid value '<it>' for ..." and
/// "unrecognized subcommand '<it>'" would print them.
///
/// The rule is narrow: an element clap quotes is shown only when it occurs
/// in an argv element before the first `--auth-token` (or `--auth-token=`)
/// and in none from that flag on; anything else is redacted, so an element
/// it cannot place is redacted (fail closed). Two quoted values are never
/// redacted: an empty one, which is clap's missing value ("a value is
/// required for ..."), and `--auth-token` itself (`lambo --auth-token x
/// serve-web`), which is the flag, not a value.
///
/// With a redaction, clap's suggestions, which can repeat the element or
/// hint at it, are replaced by one fixed tip ([`ARGV_REDACTED_TIP`]), and
/// its usage line, which can name its did-you-mean flag for the element, by
/// the subcommand's plain usage. The kind, hence the exit code (2), is
/// clap's. Without `--auth-token` in argv the error is unchanged.
///
/// Not redacted: a value parser's own message after an invalid value
/// (": invalid digit found in string"). That is safe today because the
/// parsers of every flag `serve` and `serve-web` accept (`u16`, `u32`,
/// `usize`, `IpAddr`, strings, paths) never echo their input there; a new
/// flag whose parser does would need this revisited.
fn redact_auth_token_echo(mut err: clap::Error, argv: &[std::ffi::OsString]) -> clap::Error {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    let args: Vec<String> = argv
        .iter()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let Some(flag) = args
        .iter()
        .position(|a| a == "--auth-token" || a.starts_with("--auth-token="))
    else {
        return err;
    };
    let (before, from_flag) = args.split_at(flag);
    let shown = |quoted: &str| {
        quoted.is_empty()
            || quoted == "--auth-token"
            || (before.iter().any(|a| a.contains(quoted))
                && !from_flag.iter().any(|a| a.contains(quoted)))
    };
    let mut quoting = vec![ContextKind::InvalidValue, ContextKind::InvalidSubcommand];
    if err.kind() == ErrorKind::UnknownArgument {
        // For other kinds `InvalidArg` is the defined flag, not argv.
        quoting.push(ContextKind::InvalidArg);
    }
    let mut redacted = false;
    for kind in quoting {
        let quoted = match err.get(kind) {
            Some(ContextValue::String(q)) => q.clone(),
            _ => continue,
        };
        if !shown(&quoted) {
            err.insert(kind, ContextValue::String(ARGV_REDACTED.to_owned()));
            redacted = true;
        }
    }
    if redacted {
        for kind in [
            ContextKind::SuggestedArg,
            ContextKind::SuggestedValue,
            ContextKind::SuggestedSubcommand,
        ] {
            err.remove(kind);
        }
        let mut tip = clap::builder::StyledStr::new();
        tip.push_str(ARGV_REDACTED_TIP);
        err.insert(ContextKind::Suggested, ContextValue::StyledStrs(vec![tip]));
        if let Some(ContextValue::StyledStr(usage)) = err.get(ContextKind::Usage) {
            let plain = plain_usage(&usage.to_string());
            err.insert(ContextKind::Usage, ContextValue::StyledStr(plain));
        }
    }
    err
}

/// The plain usage of the (sub)command clap was parsing, read off clap's
/// own usage line for the error (`Usage: lambo serve-web --port <PORT>`):
/// the words after the binary name that name a subcommand path, then that
/// command's usage with no arguments. The same for every argv after the
/// flag, whatever flag clap's line suggested. clap's generated `help`
/// subcommand is not found this way, so its errors get `lambo`'s usage.
fn plain_usage(clap_usage: &str) -> clap::builder::StyledStr {
    let mut command = Cli::command();
    command.build();
    let words = clap_usage
        .trim_start()
        .strip_prefix("Usage:")
        .unwrap_or(clap_usage)
        .split_whitespace()
        .skip(1);
    let mut current = &mut command;
    for word in words {
        if current.find_subcommand(word).is_none() {
            break;
        }
        current = current.find_subcommand_mut(word).expect("found just above");
    }
    current.render_usage()
}

/// The missing-session refusal, rendered the way clap rendered a missing
/// required `--session` before the flag became optional (#32 PR 8), with the
/// resolver's hint (or none) under the clap text. Returns clap's usage exit
/// code.
fn session_refusal(hint: Option<&str>) -> ExitCode {
    let mut command = Cli::command();
    command.build();
    let mut message = lambo::config::SESSION_REQUIRED.to_owned();
    if let Some(hint) = hint {
        message.push_str("\n\n");
        message.push_str(hint);
    }
    let err = match command.find_subcommand_mut("serve") {
        Some(serve) => serve.error(clap::error::ErrorKind::MissingRequiredArgument, message),
        None => command.error(clap::error::ErrorKind::MissingRequiredArgument, message),
    };
    let _ = err.print();
    ExitCode::from(2)
}

/// One startup line saying where a stdio serve's session came from, plus one
/// WARN when `~` entries were skipped. Names the configured entry, never the
/// working directory or `$HOME`.
fn log_session_source(selected: &lambo::config::SelectedSession) {
    use lambo::config::SessionSource;
    let session = selected.session.as_str();
    if selected.tilde_entries_skipped {
        tracing::warn!(
            "HOME is not set to an absolute path, so [[serve.projects]] entries starting with `~` \
             were skipped"
        );
    }
    match &selected.source {
        SessionSource::Flag => {}
        SessionSource::Project { path } => tracing::info!(
            session,
            project_path = %path,
            "session selected by the lambo.toml [[serve.projects]] entry covering the working directory"
        ),
        SessionSource::DefaultSession => tracing::info!(
            session,
            "session is [serve] default_session: no [[serve.projects]] entry covers the working directory"
        ),
        SessionSource::DefaultSessionCwdUnavailable => tracing::warn!(
            session,
            "the working directory could not be canonicalized, so [[serve.projects]] was skipped; \
             using [serve] default_session"
        ),
    }
}

fn main() -> ExitCode {
    // `Cli::parse` with the parse error's `--auth-token` echo redacted (#315).
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let cli = match Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(err) => redact_auth_token_echo(err, &argv).exit(),
    };
    let config = cli.config.as_deref();

    let Some(cmd) = cli.command else {
        eprintln!("lambo: pass a subcommand (try --help)");
        return ExitCode::from(2);
    };

    // `lambo canon` reads a store file it is given, not lambo.toml, and
    // builds no backend (#36 PR 5).
    let cmd = match cmd {
        Commands::Canon { action } => return run_canon(action),
        other => other,
    };

    // One-shot writers otherwise have no subscriber. Restrict diagnostics to
    // the attach coverage event; serve configures its own tracing below.
    if matches!(
        cmd,
        Commands::Derive { .. }
            | Commands::DeriveImage { .. }
            | Commands::RecordAction { .. }
            | Commands::Reserve { .. }
            | Commands::Release { .. }
    ) {
        use tracing_subscriber::prelude::*;
        let filter = tracing_subscriber::filter::filter_fn(|metadata| {
            metadata.target() == "lambo::memory::missing_vectors"
                && *metadata.level() == tracing::Level::WARN
        });
        let _ = tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(std::io::stderr)
                    .with_ansi(false)
                    .with_filter(filter),
            )
            .try_init();
    }

    let allow_embedding_mismatch = cmd.allow_embedding_mismatch();

    // `lambo serve`'s usage checks, before any backend is built (#32 PR 4).
    let mut serve_plan = match &cmd {
        Commands::Serve {
            session,
            transport,
            auth_token,
            bind,
            ledger,
            ledger_heartbeat,
            feedback,
            ..
        } => match serve_preflight(
            ServeFlags {
                session,
                transport,
                auth_token: auth_token.clone(),
                bind: *bind,
                ledger: ledger.as_deref(),
                ledger_heartbeat: *ledger_heartbeat,
                feedback: feedback.as_deref(),
            },
            config,
        ) {
            Ok(plan) => Some(plan),
            Err(code) => return code,
        },
        _ => None,
    };
    // `serve-web` takes `[web]` (#4) from the same single read of
    // `lambo.toml` that builds its backends, as `serve` takes `[serve]`. Its
    // served sessions are planned here, before any backend or model is
    // built, so an empty or bad set is exit 2 at once (#4 PR 2).
    let mut web = lambo::config::WebConfig::default();
    let mut served_web = None;
    let loaded = match &cmd {
        Commands::ServeWeb {
            session,
            allowed_host,
            auth_token,
            no_embedder,
            discover_sessions,
            bind,
            ..
        } => match LamboFile::load_resolved(config) {
            Ok(file) => {
                web = file.web.clone();
                // #247: the flag turns the embedder off; it never turns a
                // file's `embedder = false` back on.
                if *no_embedder {
                    web.embedder = Some(false);
                }
                // #276: the flag turns discovery on; it never turns a
                // configured `discover_sessions = true` off.
                web.discover_sessions |= *discover_sessions;
                // #4 PR 3: the credentials too, so an unset variable or a
                // shared token costs no model load.
                let planned = lambo::cli::serve_web::plan_sessions(session, &web).and_then(|s| {
                    let h = lambo::cli::serve_web::plan_allowed_hosts(allowed_host, &web)?;
                    let c = lambo::cli::serve_web::plan_credentials(
                        auth_token.as_ref(),
                        &web,
                        &file.serve,
                    )?;
                    // #316: an exposed bind with no credential, before
                    // any backend, exit 2 as `lambo serve`'s.
                    lambo::cli::serve_web::plan_bind(*bind, auth_token.as_ref(), &c)?;
                    Ok((s, h, c))
                });
                match planned {
                    Ok(plan) => served_web = Some(plan),
                    Err(e) => {
                        eprintln!("lambo serve-web: {e}");
                        return ExitCode::from(e.exit_code());
                    }
                }
                Some(file)
            }
            Err(e) => {
                eprintln!("lambo serve-web: failed to build backends: {e}");
                return ExitCode::FAILURE;
            }
        },
        _ => serve_plan
            .as_mut()
            .map(|plan| std::mem::take(&mut plan.file)),
    };

    // Construct once; when Memory/serve land, pass `Resolved` into the command body.
    let mut resolved = match resolve_for_command(&cmd, config, loaded) {
        Ok(r) => r,
        Err(e) => {
            let what = if matches!(
                cmd,
                Commands::Session {
                    action: SessionAction::Verify { .. }
                }
            ) {
                "failed to resolve verify inputs"
            } else if matches!(cmd, Commands::Embed { .. }) {
                "failed to resolve embedder"
            } else if cmd.needs_embedder() {
                "failed to build backends"
            } else {
                "failed to resolve store"
            };
            eprintln!("lambo {}: {what}: {e}", cmd.name());
            return ExitCode::FAILURE;
        }
    };
    if allow_embedding_mismatch {
        match &mut resolved {
            Resolved::Full(backends) => backends.allow_embedding_mismatch = true,
            Resolved::StoreOnly { .. }
            | Resolved::EmbedderOnly(_)
            | Resolved::Classification(_)
            | Resolved::Split(_)
            | Resolved::Verify(_) => {
                unreachable!("writer override requires full backends")
            }
        }
    }

    match (cmd, resolved) {
        (
            Commands::Session {
                action:
                    SessionAction::Classify {
                        session,
                        rules,
                        overrides,
                        reviewed_assignments,
                        output,
                        ..
                    },
            },
            Resolved::Classification(source),
        ) => run_async(
            "session classify",
            lambo::cli::session::classify_session(
                source,
                lambo::cli::session::ClassifyArgs {
                    session,
                    rules,
                    overrides,
                    reviewed_assignments,
                    output,
                },
            ),
        ),
        (
            Commands::Session {
                action:
                    SessionAction::Split {
                        session,
                        plan,
                        rules,
                        reviewed_assignments,
                        overrides,
                        report,
                        dry_run,
                        ..
                    },
            },
            Resolved::Split(io),
        ) => run_async(
            "session split",
            lambo::cli::session::split_session(
                *io,
                lambo::cli::session::SplitArgs {
                    session,
                    plan,
                    rules,
                    reviewed_assignments,
                    overrides,
                    report,
                    dry_run,
                },
            ),
        ),
        (
            Commands::Session {
                action:
                    SessionAction::Verify {
                        session,
                        plan,
                        queries,
                        report,
                        top_k,
                        max_tokens,
                        traversal_depth,
                        at,
                        aggregate_only,
                        ..
                    },
            },
            Resolved::Verify(io),
        ) => run_async("session verify", async move {
            let at = at.as_deref().map(lambo::cli::canon::parse_at).transpose()?;
            lambo::cli::session::verify_session(
                *io,
                lambo::cli::session::VerifyArgs {
                    session,
                    plan,
                    queries,
                    report,
                    top_k,
                    max_tokens,
                    traversal_depth,
                    at,
                    aggregate_only,
                },
            )
            .await
        }),

        (
            Commands::Serve {
                session: _,
                agent,
                transport: _,
                port,
                bind,
                auth_token: _,
                max_sessions,
                rate_limit_rps,
                allow_embedding_mismatch: _,
                ledger,
                ledger_heartbeat,
                feedback,
            },
            Resolved::Full(backends),
        ) => {
            // Tracing is up, the transport parsed and the sessions pinned:
            // `serve_preflight`, before the backends were built.
            // The legacy token and the credentials were resolved there too
            // (#32 PR 5).
            let ServePlan {
                transport,
                pinned,
                auth_token,
                credentials,
                bounds,
                layers,
                ..
            } = serve_plan.expect("serve_preflight ran for serve");
            // Both ledger configuration errors (a zero `--ledger-heartbeat`,
            // or one without `--ledger`) and an exposed bind without a
            // credential were refused by `serve_preflight`, exit 2 (#316).
            // `mcp::serve` checks them again for library callers.
            let opts = ServeOptions {
                session: pinned.default,
                sessions: pinned.sessions,
                agent,
                transport,
                port,
                bind,
                auth_token,
                credentials,
                max_sessions,
                rate_limit_rps,
                ledger,
                ledger_heartbeat: ledger_heartbeat.map(std::time::Duration::from_secs),
                feedback,
                bounds,
                layers,
            };

            // `backends` is the single resolve from `resolve_for_command` above
            // — serve does not resolve again (Level B single construction site).
            let runtime = match tokio::runtime::Runtime::new() {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("lambo serve: failed to start tokio runtime: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let result = runtime.block_on(lambo::mcp::serve(opts, *backends));

            // Do not let the runtime's `Drop` wait for blocking tasks.
            // The stdio transport parks a **blocking** read on stdin, and
            // `Runtime::drop` waits for blocking tasks to return — so after a
            // SIGINT/SIGTERM the process sat there with its session already
            // closed until the client happened to close stdin, and a supervisor
            // escalated to SIGKILL. `serve` has already awaited `Memory::close`
            // by this point, so the tail is durable and the parked read holds
            // nothing but a file descriptor.
            runtime.shutdown_background();

            match result {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("lambo serve: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        // The read-only demo window. Reader path: `run_async` owns the
        // runtime exactly as it does for `recall`, and the command body takes
        // the single `ResolvedBackends` from `resolve_for_command` above.
        (
            Commands::ServeWeb {
                session: _,
                port,
                bind,
                auth_token,
                allowed_host: _,
                no_embedder: _,
                discover_sessions: _,
            },
            Resolved::Full(backends),
        ) => run_async(
            "serve-web",
            lambo::cli::serve_web::run(
                *backends,
                lambo::cli::serve_web::Args {
                    // Planned before the backends, above.
                    session: served_web
                        .as_ref()
                        .map(|(p, _, _)| p.default.clone())
                        .unwrap_or_default(),
                    sessions: served_web
                        .as_ref()
                        .map(|(p, _, _)| p.sessions.clone())
                        .unwrap_or_default(),
                    allowed_hosts: served_web
                        .as_ref()
                        .map(|(_, h, _)| h.clone())
                        .unwrap_or_default(),
                    credentials: served_web.map(|(_, _, c)| c).unwrap_or_default(),
                    port,
                    bind,
                    auth_token,
                    web,
                },
            ),
        ),
        (
            Commands::Demo {
                scenario,
                session,
                allow_embedding_mismatch: _,
            },
            Resolved::Full(backends),
        ) => run_async(
            "demo",
            lambo::cli::demo::run(*backends, lambo::cli::demo::Args { scenario, session }),
        ),
        (
            Commands::Recall {
                session,
                query,
                top_k,
                max_tokens,
                traversal_depth,
                image,
                mime,
                query_vector_json,
                query_vector_as_text,
            },
            Resolved::Full(backends),
        ) => {
            let query = query.unwrap_or_default();
            let by = lambo::cli::recall::RecallBy {
                image,
                mime,
                query_vector_json,
            };
            // #256: the context block goes to standard output, unchanged;
            // the score report goes to standard error.
            run_async("recall", async {
                let out = if query_vector_as_text {
                    lambo::cli::recall::run_reported_with_text_vector(
                        &backends,
                        &session,
                        &query,
                        by.query_vector_json
                            .as_deref()
                            .expect("clap requires a vector file"),
                        top_k,
                        max_tokens,
                        traversal_depth,
                    )
                    .await?
                } else {
                    lambo::cli::recall::run_reported(
                        &backends,
                        &session,
                        &query,
                        &by,
                        top_k,
                        max_tokens,
                        traversal_depth,
                    )
                    .await?
                };
                eprintln!("{}", out.scores);
                Ok(out.context)
            })
        }
        (
            Commands::Embed {
                query,
                document,
                origin,
                queries_file,
            },
            Resolved::EmbedderOnly(resolved),
        ) => {
            use lambo::cli::embed::{self, Input};
            let input = match (
                query.as_deref(),
                document.as_deref(),
                queries_file.as_deref(),
            ) {
                (Some(text), None, None) => Input::Query(text),
                (None, Some(text), None) => Input::Document {
                    text,
                    origin: origin.as_deref(),
                },
                (None, None, Some(path)) => Input::QueriesFile(path),
                _ => unreachable!("clap requires one embedding input"),
            };
            run_async_result(
                "embed",
                async { embed::run(&resolved, input, &mut std::io::stdout().lock()).await },
                |()| {},
            )
        }
        (Commands::Saints { session }, Resolved::StoreOnly { store, .. }) => {
            run_async("saints", lambo::cli::saints::run(store.as_ref(), &session))
        }
        (
            Commands::Inspect {
                session,
                focus,
                depth,
            },
            Resolved::StoreOnly {
                store,
                promotion_policy,
                supersede,
                ..
            },
        ) => run_async(
            "inspect",
            lambo::cli::inspect::run_with_settings(
                store.as_ref(),
                &session,
                &focus,
                depth,
                promotion_policy,
                supersede,
            ),
        ),
        (
            Commands::Stats {
                session,
                store: store_view,
                missing_vectors,
                json,
            },
            Resolved::StoreOnly { store, .. },
        ) => {
            if store_view {
                run_async("stats", lambo::cli::stats::run_store(store.as_ref(), json))
            } else {
                let session = session.expect("clap requires --session unless --store is set");
                run_async(
                    "stats",
                    lambo::cli::stats::run_with_missing_vectors(
                        store.as_ref(),
                        &session,
                        missing_vectors,
                    ),
                )
            }
        }
        (
            Commands::Provision { rekey },
            Resolved::StoreOnly {
                store, kind, dsn, ..
            },
        ) => run_async(
            "provision",
            lambo::cli::provision::run(store, kind, dsn.as_deref(), rekey),
        ),
        (
            Commands::RecallIndex {
                action: RecallIndexAction::Backfill { session },
            },
            Resolved::StoreOnly { store, .. },
        ) => run_async(
            "recall-index backfill",
            lambo::cli::recall_index::backfill(
                store.as_ref(),
                lambo::cli::recall_index::Args { session },
            ),
        ),
        (Commands::Names { action }, Resolved::StoreOnly { store, .. }) => {
            run_async("names", async move {
                use lambo::cli::names::{Action, Args};
                let args = match action {
                    NamesAction::Migrate {
                        session,
                        map,
                        apply,
                        expect_epoch,
                    } => Args {
                        session,
                        action: Action::Migrate {
                            pairs: map
                                .as_deref()
                                .map(lambo::cli::names::read_map)
                                .transpose()?
                                .unwrap_or_default(),
                        },
                        apply,
                        expect_epoch,
                    },
                    NamesAction::Assign {
                        session,
                        name,
                        target,
                        apply,
                        expect_epoch,
                    } => Args {
                        session,
                        action: Action::Assign {
                            name,
                            target: lambo::cli::names::parse_id(&target)?,
                        },
                        apply,
                        expect_epoch,
                    },
                };
                lambo::cli::names::run(store.as_ref(), args).await
            })
        }
        (Commands::EraseSession { session, confirm }, Resolved::StoreOnly { store, .. }) => {
            run_async(
                "erase-session",
                lambo::cli::erase_session::run(
                    store.as_ref(),
                    lambo::cli::erase_session::Args { session, confirm },
                ),
            )
        }
        (
            Commands::Derive {
                repo_scope,
                session,
                agent,
                content,
                name,
                kind,
                parent_of,
                concept,
                depends_on,
                against,
                allow_embedding_mismatch: _,
            },
            Resolved::Full(backends),
        ) => run_async(
            "derive",
            lambo::cli::derive::run(
                *backends,
                lambo::cli::derive::Args {
                    repo_scope,
                    session,
                    agent,
                    content,
                    name,
                    kind,
                    parent_of,
                    concept,
                    depends_on,
                    against,
                },
            ),
        ),
        (
            Commands::DeriveImage {
                session,
                agent,
                caption,
                kind,
                image_id,
                image,
                mime,
                vector_json,
                parent_of,
                allow_embedding_mismatch: _,
            },
            Resolved::Full(backends),
        ) => run_async(
            "derive-image",
            lambo::cli::derive_image::run(
                *backends,
                lambo::cli::derive_image::Args {
                    session,
                    agent,
                    caption,
                    kind,
                    image_id,
                    image,
                    mime,
                    vector_json,
                    parent_of,
                },
            ),
        ),
        (
            Commands::RecordAction {
                repo_scope,
                session,
                agent,
                action,
                produces,
                modifies,
                depends_on,
                against,
                allow_embedding_mismatch: _,
            },
            Resolved::Full(backends),
        ) => run_async(
            "record-action",
            lambo::cli::record_action::run(
                *backends,
                lambo::cli::record_action::Args {
                    repo_scope,
                    session,
                    agent,
                    action,
                    produces,
                    modifies,
                    depends_on,
                    against,
                },
            ),
        ),
        (
            Commands::Reserve {
                session,
                agent,
                node,
                ttl_seconds,
                allow_embedding_mismatch: _,
            },
            Resolved::Full(backends),
        ) => run_async(
            "reserve",
            lambo::cli::reserve::reserve(
                *backends,
                lambo::cli::reserve::ReserveArgs {
                    session,
                    agent,
                    node,
                    ttl_seconds,
                },
            ),
        ),
        (
            Commands::Release {
                session,
                agent,
                node,
                allow_embedding_mismatch: _,
            },
            Resolved::Full(backends),
        ) => run_async(
            "release",
            lambo::cli::reserve::release(
                *backends,
                lambo::cli::reserve::ReleaseArgs {
                    session,
                    agent,
                    node,
                },
            ),
        ),
        (
            Commands::ReEmbed {
                session,
                agent,
                allow_embedding_mismatch: _,
                missing_only,
                drop_image_vectors,
                rewrite_same_contract,
                repin_canary,
            },
            Resolved::Full(backends),
        ) => run_async(
            "re-embed",
            lambo::cli::re_embed::run(
                *backends,
                lambo::cli::re_embed::Args {
                    session,
                    agent,

                    // The verb refuses it outright; the resolve-level flip
                    // below still lands on ResolvedBackends and is ignored.
                    allow_embedding_mismatch,
                    missing_only,
                    drop_image_vectors,
                    rewrite_same_contract,
                    repin_canary,
                    config: config.map(std::path::Path::to_path_buf),
                },
            ),
        ),
        _ => {
            // needs_embedder / resolve_for_command pairing is exhaustive in practice.
            eprintln!("lambo: internal resolve mismatch");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    /// A unique scratch directory removed on drop, so a failing test leaves
    /// nothing under `$TMPDIR`. (`main.rs` is its own crate, so it cannot reach
    /// the library's `test_util::ScratchDir`.) Gated like its only user.
    #[cfg(all(feature = "store-memory", feature = "embed-bge"))]
    struct ScratchDir(std::path::PathBuf);

    #[cfg(all(feature = "store-memory", feature = "embed-bge"))]
    impl ScratchDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "lambo-cli-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    #[cfg(all(feature = "store-memory", feature = "embed-bge"))]
    impl std::ops::Deref for ScratchDir {
        type Target = std::path::Path;
        fn deref(&self) -> &std::path::Path {
            &self.0
        }
    }

    #[cfg(all(feature = "store-memory", feature = "embed-bge"))]
    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_parses_help_structure() {
        Cli::command().debug_assert();
    }

    /// #36 PR 5: `lambo canon` parses its two actions and needs no backend.
    #[test]
    fn canon_actions_parse_and_need_no_backend() {
        let dry = Cli::try_parse_from([
            "lambo",
            "canon",
            "dry-run",
            "--store",
            "copy.db",
            "--session",
            "s",
            "--policy",
            "solo",
            "--at",
            "2026-10-12T12:00:00Z",
            "--json",
            "--baseline",
            "before.json",
        ])
        .unwrap();
        let cmd = dry.command.unwrap();
        assert_eq!(cmd.name(), "canon");
        assert!(!cmd.needs_embedder());
        assert!(!cmd.allow_embedding_mismatch());
        let preview = Cli::try_parse_from([
            "lambo",
            "canon",
            "alias-preview",
            "--store",
            "copy.db",
            "--session",
            "s",
            "--map",
            "aliases.map",
            "--verbose",
        ])
        .unwrap();
        assert!(matches!(
            preview.command,
            Some(Commands::Canon {
                action: CanonAction::AliasPreview { verbose: true, .. }
            })
        ));
        // #178: --similar and its options; the options need --similar, and
        // --similar and --map are exclusive. Defaults do not trip `requires`.
        let base = [
            "lambo",
            "canon",
            "alias-preview",
            "--store",
            "c.db",
            "--session",
            "s",
        ];
        assert!(Cli::try_parse_from(base).is_ok());
        let with = |extra: &[&str]| {
            Cli::try_parse_from(base.iter().chain(extra.iter()).copied().collect::<Vec<_>>())
        };
        let similar = with(&[
            "--similar",
            "--jaccard",
            "0.8",
            "--no-vectors",
            "--overrides",
            "o.txt",
        ])
        .unwrap();
        assert!(matches!(
            similar.command,
            Some(Commands::Canon {
                action: CanonAction::AliasPreview {
                    similar: true,
                    no_vectors: true,
                    ..
                }
            })
        ));
        assert!(with(&["--jaccard", "0.8"]).is_err());
        assert!(with(&["--overrides", "o.txt"]).is_err());
        assert!(with(&["--similar", "--map", "m.txt"]).is_err());
        // --store and --session are required.
        assert!(Cli::try_parse_from(["lambo", "canon", "dry-run", "--session", "s"]).is_err());
        assert!(Cli::try_parse_from(["lambo", "canon", "dry-run", "--store", "x"]).is_err());
    }

    #[test]
    fn h1_embedding_mismatch_override_is_explicit_and_writer_only() {
        let parsed = Cli::try_parse_from([
            "lambo",
            "serve",
            "--session",
            "s",
            "--allow-embedding-mismatch",
        ])
        .unwrap();
        assert!(parsed.command.as_ref().unwrap().allow_embedding_mismatch());

        let reader = Cli::try_parse_from([
            "lambo",
            "recall",
            "--session",
            "s",
            "--query",
            "q",
            "--allow-embedding-mismatch",
        ]);
        assert!(
            reader.is_err(),
            "clap must reject the dangerous override on readers"
        );

        let mut writer_help = Vec::new();
        Cli::command()
            .find_subcommand_mut("serve")
            .unwrap()
            .write_long_help(&mut writer_help)
            .unwrap();
        assert!(String::from_utf8(writer_help)
            .unwrap()
            .contains("--allow-embedding-mismatch"));

        for reader in ["recall", "serve-web", "saints", "inspect", "stats"] {
            let mut help = Vec::new();
            Cli::command()
                .find_subcommand_mut(reader)
                .unwrap()
                .write_long_help(&mut help)
                .unwrap();
            assert!(
                !String::from_utf8(help)
                    .unwrap()
                    .contains("--allow-embedding-mismatch"),
                "{reader} help must not advertise a writer-only override"
            );
        }
    }

    #[test]
    fn serve_session_is_optional_at_parse_time() {
        // #32 PR 8: lambo.toml can supply a stdio serve's session, and PR 4
        // an HTTP serve's; the refusals live in `serve_preflight`, after the
        // file is read.
        let parsed = Cli::try_parse_from(["lambo", "serve"]).unwrap();
        assert!(matches!(
            parsed.command,
            Some(Commands::Serve { ref session, .. }) if session.is_empty()
        ));
        let flagged = Cli::try_parse_from(["lambo", "serve", "--session", "s"]).unwrap();
        assert!(matches!(
            flagged.command,
            Some(Commands::Serve { ref session, .. }) if session == &["s"]
        ));
    }

    #[test]
    fn every_subcommand_and_required_arg_has_help() {
        let cmd = Cli::command();
        walk_help(&cmd, "lambo");
    }

    fn walk_help(cmd: &clap::Command, path: &str) {
        for sub in cmd.get_subcommands() {
            if sub.get_name() == "help" {
                continue;
            }
            let here = format!("{path} {}", sub.get_name());
            assert!(
                sub.get_about().is_some() || sub.get_long_about().is_some(),
                "{here} must have about/long_about"
            );
            for arg in sub.get_arguments() {
                let id = arg.get_id().as_str();
                if matches!(id, "help" | "version") {
                    continue;
                }
                assert!(
                    arg.get_help().is_some() || arg.get_long_help().is_some(),
                    "{here} --{id} must have help"
                );
            }
            walk_help(sub, &here);
        }
    }

    #[test]
    fn f18_no_cli_flag_accepts_a_client_timestamp() {
        const BANNED: &[&str] = &[
            "timestamp",
            "created_at",
            "createdat",
            "now",
            "time",
            "when",
            "date",
            "occurred_at",
            "logical_time",
        ];
        fn normalize(raw: &str) -> String {
            raw.to_lowercase().replace('-', "_")
        }
        fn looks_banned(raw: &str) -> Option<&'static str> {
            let n = normalize(raw);
            BANNED.iter().copied().find(|b| n.contains(b))
        }
        fn walk(cmd: &clap::Command) {
            for arg in cmd.get_arguments() {
                let mut tokens = vec![arg.get_id().as_str().to_string()];
                if let Some(long) = arg.get_long() {
                    tokens.push(long.to_string());
                }
                if let Some(aliases) = arg.get_all_aliases() {
                    for alias in aliases {
                        tokens.push(alias.to_string());
                    }
                }
                for token in &tokens {
                    if let Some(hit) = looks_banned(token) {
                        panic!(
                            "F18: CLI flag '{token}' contains banned client-timestamp token '{hit}'"
                        );
                    }
                }
            }
            for sub in cmd.get_subcommands() {
                walk(sub);
            }
        }
        walk(&Cli::command());
    }

    /// `provision --help` names every kind it provisions. `postgres` has
    /// long been a shipped, tested provision path, and it is exactly
    /// the verb the DSN-precedence findings are about, so the operator most in
    /// need of the sentence is the one reading this line.
    #[test]
    fn provision_help_names_every_store_kind_it_provisions() {
        let provision = Cli::command()
            .get_subcommands()
            .find(|c| c.get_name() == "provision")
            .expect("provision subcommand")
            .clone();
        let about = provision
            .get_about()
            .map(ToString::to_string)
            .unwrap_or_default();
        for kind in ["SQLite", "Postgres", "Cockroach"] {
            assert!(
                about.contains(kind),
                "provision --help must name {kind}: {about}"
            );
        }
    }

    /// #22 PR 6: `--query` is required unless `--image` or
    /// `--query-vector-json` is given; the two are exclusive, and `--mime`
    /// needs `--image`.
    #[test]
    fn recall_query_is_optional_only_beside_an_image_or_a_vector() {
        let parse = |args: &[&str]| {
            let mut all = vec!["lambo", "recall", "--session", "s"];
            all.extend_from_slice(args);
            Cli::try_parse_from(all)
        };
        assert!(parse(&[]).is_err(), "no query, no image, no vector");
        assert!(parse(&["--query", "q"]).is_ok());
        assert!(parse(&["--image", "a.png"]).is_ok());
        assert!(parse(&["--image", "a.png", "--mime", "image/png", "--query", "q"]).is_ok());
        assert!(parse(&["--query-vector-json", "v.json"]).is_ok());
        assert!(parse(&["--image", "a.png", "--query-vector-json", "v.json"]).is_err());
        assert!(parse(&["--query", "q", "--mime", "image/png"]).is_err());
        assert!(
            parse(&["--image", "a.png"])
                .unwrap()
                .command
                .unwrap()
                .needs_embedder(),
            "a recall by image embeds"
        );
    }

    #[test]
    fn saints_stats_inspect_provision_resolve_store_only() {
        let saints = Cli::try_parse_from(["lambo", "saints", "--session", "s"]).unwrap();
        assert!(
            !saints.command.unwrap().needs_embedder(),
            "saints must not construct an embedder"
        );
        let stats = Cli::try_parse_from(["lambo", "stats", "--session", "s"]).unwrap();
        assert!(
            !stats.command.unwrap().needs_embedder(),
            "stats must not construct an embedder"
        );
        let stats_store = Cli::try_parse_from(["lambo", "stats", "--store"]).unwrap();
        assert!(
            !stats_store.command.unwrap().needs_embedder(),
            "stats --store must not construct an embedder"
        );
        assert!(Cli::try_parse_from(["lambo", "stats", "--store", "--json"]).is_ok());
        assert!(Cli::try_parse_from(["lambo", "stats"]).is_err());
        assert!(Cli::try_parse_from(["lambo", "stats", "--store", "--session", "s"]).is_err());
        assert!(Cli::try_parse_from(["lambo", "stats", "--store", "--missing-vectors"]).is_err());
        assert!(Cli::try_parse_from(["lambo", "stats", "--session", "s", "--json"]).is_err());
        assert!(Cli::try_parse_from(["lambo", "stats", "--json"]).is_err());
        assert!(Cli::try_parse_from(["lambo", "stats", "--missing-vectors"]).is_err());
        let inspect = Cli::try_parse_from([
            "lambo",
            "inspect",
            "--session",
            "s",
            "--focus",
            "user schema",
        ])
        .unwrap();
        assert!(
            !inspect.command.unwrap().needs_embedder(),
            "inspect must not construct an embedder"
        );
        let provision = Cli::try_parse_from(["lambo", "provision"]).unwrap();
        assert!(!provision.command.unwrap().needs_embedder());
        let recall =
            Cli::try_parse_from(["lambo", "recall", "--session", "s", "--query", "q"]).unwrap();
        assert!(
            recall.command.unwrap().needs_embedder(),
            "recall still embeds when the store claims VECTOR_SEARCH"
        );
    }

    /// #18: the recall-index verb is an operator, store-only path.
    #[test]
    fn recall_index_backfill_parses_and_needs_no_embedder() {
        let cli =
            Cli::try_parse_from(["lambo", "recall-index", "backfill", "--session", "s"]).unwrap();
        let cmd = cli.command.unwrap();
        assert_eq!(cmd.name(), "recall-index");
        assert!(!cmd.needs_embedder());
        assert!(matches!(
            cmd,
            Commands::RecallIndex {
                action: RecallIndexAction::Backfill { ref session }
            } if session == "s"
        ));
        assert!(Cli::try_parse_from(["lambo", "recall-index", "backfill"]).is_err());
    }

    #[test]
    #[cfg(all(feature = "store-memory", feature = "embed-bge"))]
    fn resolve_backends_default_memory_and_bge() {
        use std::io::Write;
        use std::sync::{Mutex, OnceLock};

        // Bin tests link the lib without cfg(test), so use a local lock (same discipline
        // as lib `test_util::env_lock` — do not mutate env without holding a mutex).
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        let _g = LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // Every variable the resolve reads, from the one list the library
        // owns. `LAMBO_PROMOTION_POLICY` is on it not because a stray value
        // would be *invalid* — an empty one is unset and a bogus one fails
        // closed by design — but because a `LAMBO_PROMOTION_POLICY=Solo` left
        // in the ambient shell would silently change what this test resolves.
        for k in lambo::RESOLVE_ENV_VARS {
            // SAFETY: the libtest harness runs this binary's tests on
            // parallel threads, so "single-threaded" is not the argument.
            // The argument is that this is the only test in the bin target
            // that mutates the environment (`LOCK` only guards against a
            // future second one), and every Rust reader on other threads goes
            // through std, whose environment lock synchronises it with
            // `remove_var`. The residual exposure is a C library reading the
            // environment via libc while this runs, the same one the lib's
            // `test_util::EnvGuard` documents.
            unsafe { std::env::remove_var(k) };
        }

        let dir = ScratchDir::new();
        let path = dir.join("lambo-test.toml");
        {
            let mut f = std::fs::File::create(&path).unwrap();
            writeln!(
                f,
                r#"[store]
kind = "memory"
[embedder]
kind = "bge_m3"
dim = 1024
"#
            )
            .unwrap();
        }

        let full = resolve_from_config_path(Some(&path)).expect("full resolve");
        assert_eq!(full.embedding.dim, 1024);
        assert!(full.store.vector_dimensions().is_none());
        let _ = resolve_store_only(Some(&path)).expect("store only");
    }

    /// `lambo serve-web --auth-token` never echoes a malformed token (#315).
    ///
    /// Before the fix the flag was parsed through `AuthToken: FromStr`, and
    /// clap's `ValueValidation` error quoted the refused value, so a stray
    /// trailing space put the secret on stderr. Mirrors `Resolve/Auth.lean`:
    /// `render_noninterference` at `PrintPath.webFlagRefusal` (the refusal
    /// depends on the token only through its verdict),
    /// `serve_web_flag_refusal_fixed` (the issue's `'x '` and
    /// `'NOTASECRET-probe '` print the same line, naming the rule), and
    /// `web_flag_refusal_keeps_reason` (the rule is still named); the
    /// previous version is `serve_web_flag_refusal_leaks`. The refusal is
    /// still clap's `ValueValidation` usage error (exit 2) at parse time.
    ///
    /// Mutation: parse the flag through `AuthToken: FromStr` again -> red.
    #[test]
    fn serve_web_auth_token_refusal_never_quotes_the_value() {
        // Sentinels at both ends, so an echo of only a prefix or only a
        // suffix is caught too.
        let too_long = format!("NOTASECRET{}TERCESATON", "Z".repeat(4096));
        let cases: [(&str, &str); 4] = [
            ("x ", "leading or trailing whitespace"),
            (
                "NOTASECRET-probe-TERCESATON ",
                "leading or trailing whitespace",
            ),
            ("NOTASECRET\u{1}probe-TERCESATON", "outside printable ASCII"),
            (&too_long, "longer than 4096 bytes"),
        ];
        for (token, reason) in cases {
            let err = Cli::try_parse_from(["lambo", "serve-web", "--auth-token", token])
                .expect_err("a malformed --auth-token must be refused at parse time");
            let text = err.render().to_string();
            for piece in [
                format!("'{token}'").as_str(),
                "NOTASECRET",
                "TERCESATON",
                "probe",
                "ZZZZ",
            ] {
                assert!(
                    !text.contains(piece),
                    "the refused value must not be shown ({piece}): {text:?}"
                );
            }
            // What the fix keeps: clap's kind and exit code from the
            // `FromStr` parser, the flag and the rule.
            assert_eq!(
                err.kind(),
                clap::error::ErrorKind::ValueValidation,
                "{text}"
            );
            assert_eq!(err.exit_code(), 2, "{text}");
            assert!(
                text.contains("--auth-token <TOKEN>"),
                "names the flag: {text}"
            );
            assert!(text.contains(reason), "names the rule ({reason}): {text}");
        }
        // Two tokens refused for the same reason print the same error.
        let line = |token: &str| {
            Cli::try_parse_from(["lambo", "serve-web", "--auth-token", token])
                .expect_err("refused")
                .render()
                .to_string()
        };
        assert_eq!(line("x "), line("NOTASECRET-probe-TERCESATON "));
    }

    /// `serve-web`'s `--auth-token` refusal says what `serve`'s says, word
    /// for word (#315): `serve` driven through clap and
    /// [`http_auth_token_check`], the check `lambo serve --transport http`
    /// runs and prints. Mirrors `Resolve/Auth.lean`'s `web_flag_refusal_eq_serve`.
    #[test]
    fn serve_web_auth_token_refusal_line_is_serves() {
        let web = Cli::try_parse_from(["lambo", "serve-web", "--auth-token", "x "])
            .expect_err("refused")
            .render()
            .to_string();
        let parsed = Cli::try_parse_from([
            "lambo",
            "serve",
            "--transport",
            "http",
            "--auth-token",
            "x ",
        ])
        .expect("serve takes the value as given and checks it later");
        let Some(Commands::Serve { auth_token, .. }) = parsed.command else {
            panic!("parsed as serve");
        };
        let serve = http_auth_token_check(auth_token)
            .expect_err("an HTTP serve refuses it")
            .render()
            .to_string();
        let first = |s: &str| s.lines().next().unwrap_or_default().to_string();
        assert_eq!(first(&web), first(&serve));
        assert!(first(&web).ends_with("(the value is not shown)"), "{web}");
        assert!(serve.contains("Usage: lambo serve "), "{serve}");
        assert!(web.contains("Usage: lambo serve-web "), "{web}");
    }

    /// The argv of `lambo <sub> [pre..] --auth-token <tail..>`.
    fn argv_with_token(sub: &str, pre: &[&str], tail: &[&str]) -> Vec<std::ffi::OsString> {
        let mut argv = vec!["lambo", sub];
        if sub == "serve" {
            argv.extend(["--transport", "http"]);
        }
        argv.extend(pre);
        argv.push("--auth-token");
        argv.extend(tail);
        argv.into_iter().map(Into::into).collect()
    }

    /// The parse error `main` prints for `argv`.
    fn parse_error_text(argv: &[std::ffi::OsString]) -> (clap::Error, String) {
        let err = redact_auth_token_echo(
            Cli::try_parse_from(argv).expect_err("refused at parse"),
            argv,
        );
        let text = err.render().to_string();
        (err, text)
    }

    /// The `serve` or `serve-web` behind a parsed `--auth-token` value, as
    /// the raw string it was given (`serve-web`'s `AuthToken` is compared
    /// through a fresh check, its `Debug` being redacted).
    fn parsed_token_is(cli: Cli, token: &str) -> bool {
        match cli.command {
            Some(Commands::Serve {
                auth_token: Some(AuthTokenArg(raw)),
                ..
            }) => raw == std::ffi::OsStr::new(token),
            Some(Commands::ServeWeb {
                auth_token: Some(t),
                ..
            }) => {
                let again: lambo::cli::serve_web::AuthToken =
                    check_auth_token(std::ffi::OsStr::new(token)).expect("valid");
                t == again
            }
            other => panic!("{other:?}"),
        }
    }

    /// A spaced `--auth-token` followed by something that looks like a flag
    /// is refused at parse time (exit 2, so nothing starts), never taken as
    /// the token, and never shown, on `serve` and `serve-web` (#315). With
    /// `allow_hyphen_values` (a26ffd30) each of these was the token and the
    /// server started. Mirrors `Resolve/Auth.lean`'s
    /// `authFlagValue_spaced_none_iff` and `re_review_fixed` (previous
    /// version: `b1_fail_open`).
    #[test]
    fn auth_token_followed_by_a_flag_is_refused() {
        let tails: [&[&str]; 7] = [
            &["-h"],
            &["--session"],
            &["--port=7718"],
            &["--allow-embedding-mismatch"],
            &["-NOTASECRET-TERCESATON"],
            &["--NOTASECRET-TERCESATON"],
            &["-h", "--session", "s"],
        ];
        for sub in ["serve", "serve-web"] {
            for tail in tails {
                let argv = argv_with_token(sub, &[], tail);
                let (err, text) = parse_error_text(&argv);
                assert_eq!(err.exit_code(), 2, "{sub} {tail:?}: {text}");
                assert!(
                    !matches!(
                        err.kind(),
                        clap::error::ErrorKind::DisplayHelp
                            | clap::error::ErrorKind::DisplayVersion
                    ),
                    "{sub} {tail:?}: {text}"
                );
                for piece in ["NOTASECRET", "TERCESATON"] {
                    assert!(!text.contains(piece), "{sub} {tail:?}: {text}");
                }
            }
            // A known flag right after it: clap's missing value, unredacted.
            let (_, text) = parse_error_text(&argv_with_token(sub, &[], &["-h"]));
            assert!(
                text.contains("a value is required for '--auth-token <TOKEN>'"),
                "{text}"
            );
        }
    }

    /// `--auth-token=<v>` takes a value starting with `-`, as the base did
    /// (#315 re-review). Mirrors `Resolve/Auth.lean`'s `authFlagValue_eq_form`.
    #[test]
    fn auth_token_eq_form_takes_a_hyphen_value() {
        for sub in ["serve", "serve-web"] {
            for token in ["-abc", "--abc"] {
                let mut argv = vec!["lambo", sub];
                if sub == "serve" {
                    argv.extend(["--transport", "http"]);
                }
                let flag = format!("--auth-token={token}");
                argv.push(&flag);
                let cli = Cli::try_parse_from(&argv)
                    .unwrap_or_else(|e| panic!("{sub} {flag}: {}", e.render()));
                assert!(parsed_token_is(cli, token), "{sub}: {token}");
            }
        }
    }

    /// A missing value keeps clap's "a value is required" message, with no
    /// redaction and no tip (#315). Mirrors `Resolve/Auth.lean`'s
    /// `missing_value_kept`.
    #[test]
    fn missing_value_keeps_clap_message() {
        for sub in ["serve", "serve-web"] {
            for (argv, flag) in [
                (argv_with_token(sub, &[], &[]), "--auth-token <TOKEN>"),
                (argv_with_token(sub, &[], &["-h"]), "--auth-token <TOKEN>"),
                (
                    argv_with_token(sub, &[], &["tok", "--session"]),
                    "--session <SESSION>",
                ),
            ] {
                let (err, text) = parse_error_text(&argv);
                assert_eq!(err.exit_code(), 2, "{text}");
                assert!(
                    text.contains(&format!(
                        "a value is required for '{flag}' but none was supplied"
                    )),
                    "{text}"
                );
                assert!(!text.contains(ARGV_REDACTED), "{text}");
                assert!(!text.contains("tip:"), "{text}");
            }
        }
    }

    /// An invalid value of an accepted flag after `--auth-token` is
    /// redacted: it may be a piece of the token (#315, the
    /// `InvalidValue` branch). Mirrors `Resolve/Auth.lean`'s
    /// `quotedRender_noninterference` and `re_review_fixed`.
    #[test]
    fn invalid_value_after_auth_token_is_redacted() {
        for sub in ["serve", "serve-web"] {
            let argv = argv_with_token(sub, &[], &["a", "--port", "NOTASECRET-TERCESATON"]);
            let raw = Cli::try_parse_from(&argv)
                .expect_err("not a port")
                .render()
                .to_string();
            assert!(raw.contains("NOTASECRET"), "previous version leaked: {raw}");
            let (err, text) = parse_error_text(&argv);
            assert_eq!(err.exit_code(), 2, "{text}");
            assert!(
                text.contains("invalid value '<redacted>' for '--port <PORT>'"),
                "{text}"
            );
            for piece in ["NOTASECRET", "TERCESATON"] {
                assert!(!text.contains(piece), "{sub}: {text}");
            }
        }
    }

    /// An unrecognized subcommand quoted after `--auth-token` is redacted
    /// (#315, the `InvalidSubcommand` branch): clap's real one
    /// for `lambo help --auth-token=<v>`, and one built here with a value
    /// that is only a later element.
    #[test]
    fn unrecognized_subcommand_after_auth_token_is_redacted() {
        let argv: Vec<std::ffi::OsString> = ["lambo", "help", "--auth-token=NOTASECRET"]
            .into_iter()
            .map(Into::into)
            .collect();
        let raw = Cli::try_parse_from(&argv).expect_err("not a subcommand");
        assert_eq!(raw.kind(), clap::error::ErrorKind::InvalidSubcommand);
        assert!(raw.render().to_string().contains("NOTASECRET"));
        let (err, text) = parse_error_text(&argv);
        assert_eq!(err.exit_code(), 2, "{text}");
        assert!(
            text.contains("unrecognized subcommand '<redacted>'"),
            "{text}"
        );
        assert!(!text.contains("NOTASECRET"), "{text}");

        use clap::error::{ContextKind, ContextValue, ErrorKind};
        let mut command = Cli::command();
        command.build();
        let mut err = clap::Error::new(ErrorKind::InvalidSubcommand).with_cmd(&command);
        err.insert(
            ContextKind::InvalidSubcommand,
            ContextValue::String("NOTASECRET-sub".to_owned()),
        );
        let argv: Vec<std::ffi::OsString> = ["lambo", "--auth-token", "NOTASECRET-sub"]
            .into_iter()
            .map(Into::into)
            .collect();
        let raw = err.render().to_string();
        assert!(raw.contains("NOTASECRET"), "{raw}");
        let text = redact_auth_token_echo(err, &argv).render().to_string();
        assert!(
            text.contains("unrecognized subcommand '<redacted>'"),
            "{text}"
        );
        assert!(!text.contains("NOTASECRET"), "{text}");
    }

    /// clap's "unexpected value '<it>' for '--flag' found; no more were
    /// expected" (`TooManyValues`, a value given to a flag that takes none)
    /// quotes it through `InvalidValue` and is redacted after
    /// `--auth-token` (#315 re-review). Mirrors `Resolve/Auth.lean`'s
    /// `Quote.tooManyValues`.
    #[test]
    fn unexpected_value_after_auth_token_is_redacted() {
        let argv = argv_with_token(
            "serve",
            &[],
            &["a", "--allow-embedding-mismatch=NOTASECRET"],
        );
        let raw = Cli::try_parse_from(&argv).expect_err("a boolean flag takes no value");
        assert_eq!(raw.kind(), clap::error::ErrorKind::TooManyValues);
        assert!(raw.render().to_string().contains("NOTASECRET"));
        let (err, text) = parse_error_text(&argv);
        assert_eq!(err.exit_code(), 2, "{text}");
        assert!(
            text.contains(
                "unexpected value '<redacted>' for '--allow-embedding-mismatch' found; \
                 no more were expected"
            ),
            "{text}"
        );
        assert!(!text.contains("NOTASECRET"), "{text}");
    }

    /// The redacted usage line is that of the subcommand clap was parsing,
    /// even when an earlier element is a flag's value that names another
    /// subcommand (#315 re-review).
    #[test]
    fn redacted_usage_is_the_parsed_subcommands() {
        let argv: Vec<std::ffi::OsString> = [
            "lambo",
            "--config",
            "serve",
            "serve-web",
            "--session",
            "s",
            "--auth-token",
            "abc",
            "NOTASECRET",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        let (_, text) = parse_error_text(&argv);
        assert!(text.contains("Usage: lambo serve-web [OPTIONS]"), "{text}");
        assert!(!text.contains("NOTASECRET"), "{text}");
    }

    /// `lambo --auth-token x serve-web` names the misplaced flag: its own
    /// spelling is never redacted (#315).
    #[test]
    fn a_misplaced_auth_token_flag_is_named() {
        let argv: Vec<std::ffi::OsString> = ["lambo", "--auth-token", "NOTASECRET", "serve-web"]
            .into_iter()
            .map(Into::into)
            .collect();
        let (err, text) = parse_error_text(&argv);
        assert_eq!(err.exit_code(), 2, "{text}");
        assert!(
            text.contains("unexpected argument '--auth-token' found"),
            "{text}"
        );
        assert!(!text.contains("NOTASECRET"), "{text}");
    }

    /// An unquoted token split by a space leaves its tail in argv; clap's
    /// "unexpected argument" error must not print it, or hint at it, on
    /// `serve` or `serve-web` (#315). The raw clap error did (pinned here as
    /// the previous version, `Resolve/Auth.lean`'s `unexpected_arg_leaked`);
    /// `main` prints it through [`redact_auth_token_echo`], whose output,
    /// usage line included, is the same for every tail
    /// (`quotedRender_noninterference`, `quotedRender_unexpected_is_render`).
    /// Covers `--auth-token=`, the review probes, and a mistyped flag in the
    /// tail, whose did-you-mean clap put in its usage line.
    #[test]
    fn unexpected_argument_after_auth_token_is_not_shown() {
        let probes: [&[&str]; 6] = [
            &["NOTASECRET-a", "NOTASECRET-extra-TERCESATON"],
            &["NOTASECRET-a", "--NOTASECRET-TERCESATON"],
            &["NOTASECRET-a", "-NOTASECRET-TERCESATON"],
            &["--NOTASECRET-a", "NOTASECRET-extra-TERCESATON"],
            &["NOTASECRET-a", "b", "NOTASECRET-extra-TERCESATON"],
            &["NOTASECRET-a", "--porr", "5"],
        ];
        for sub in ["serve", "serve-web"] {
            let mut texts = Vec::new();
            for tail in probes {
                let argv = argv_with_token(sub, &[], tail);
                let raw = Cli::try_parse_from(&argv)
                    .expect_err("an extra argument is refused")
                    .render()
                    .to_string();
                // A piece of the tail is quoted; `-NOTASECRET...` as its
                // first short flag, `-N`.
                assert!(
                    tail.iter().any(|p| raw.contains(&format!("'{p}'"))) || raw.contains("'-N'"),
                    "previous version leaked: {raw}"
                );
                let (err, text) = parse_error_text(&argv);
                assert_eq!(err.kind(), clap::error::ErrorKind::UnknownArgument);
                assert_eq!(err.exit_code(), 2, "{text}");
                for piece in ["NOTASECRET", "TERCESATON", "extra", "porr", "--port"] {
                    assert!(
                        !text.contains(piece),
                        "{sub} {tail:?} shows {piece}: {text}"
                    );
                }
                assert!(
                    text.contains("unexpected argument '<redacted>' found"),
                    "{text}"
                );
                assert!(text.contains(ARGV_REDACTED_TIP), "{text}");
                texts.push(text);
            }
            assert!(texts.windows(2).all(|w| w[0] == w[1]), "{sub}: {texts:#?}");
        }
        // The `=` form: the split tail is redacted too.
        let argv: Vec<std::ffi::OsString> = [
            "lambo",
            "serve-web",
            "--auth-token=NOTASECRET-a",
            "NOTASECRET-b",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        let (_, text) = parse_error_text(&argv);
        assert!(!text.contains("NOTASECRET"), "{text}");
    }

    /// The narrow rule: an argument clap cannot place before `--auth-token`
    /// is still shown, with clap's suggestion, and an error with no
    /// `--auth-token` in argv is clap's own (#315).
    #[test]
    fn unexpected_argument_before_auth_token_is_still_shown() {
        for sub in ["serve", "serve-web"] {
            let argv = argv_with_token(sub, &["--sesion", "s"], &["NOTASECRET-tok"]);
            let (_, text) = parse_error_text(&argv);
            assert!(
                text.contains("unexpected argument '--sesion' found"),
                "{text}"
            );
            assert!(
                text.contains("--session"),
                "keeps clap's suggestion: {text}"
            );
            assert!(!text.contains("NOTASECRET"), "{text}");
        }
        let argv: Vec<std::ffi::OsString> = ["lambo", "serve-web", "--bogus"]
            .into_iter()
            .map(Into::into)
            .collect();
        let raw = Cli::try_parse_from(&argv).expect_err("refused");
        let raw_text = raw.render().to_string();
        let (_, text) = parse_error_text(&argv);
        assert_eq!(text, raw_text);
    }

    /// A non-UTF-8 `serve-web --auth-token` is refused without the value
    /// (#315), like `lambo serve`'s.
    #[cfg(unix)]
    #[test]
    fn serve_web_auth_token_non_utf8_never_quotes_the_value() {
        use std::os::unix::ffi::OsStrExt;
        let raw = std::ffi::OsStr::from_bytes(b"NOTASECRET\xff");
        let err = Cli::try_parse_from([
            std::ffi::OsStr::new("lambo"),
            std::ffi::OsStr::new("serve-web"),
            std::ffi::OsStr::new("--auth-token"),
            raw,
        ])
        .expect_err("a non-UTF-8 --auth-token must be refused");
        let text = err.render().to_string();
        assert_eq!(err.exit_code(), 2, "{text}");
        assert!(!text.contains("NOTASECRET"), "{text:?}");
    }

    /// A valid `serve-web --auth-token` parses, and `Commands`' `Debug`
    /// (derived) does not print it.
    #[test]
    fn serve_web_valid_auth_token_parses_and_debug_redacts() {
        let cli = Cli::try_parse_from(["lambo", "serve-web", "--auth-token", "NOTASECRET-ok"])
            .expect("a valid token parses");
        let shown = format!("{:?}", cli.command);
        assert!(shown.contains("<redacted>"), "{shown}");
        assert!(!shown.contains("NOTASECRET"), "{shown}");
    }
}
