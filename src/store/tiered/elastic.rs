//! The Elasticsearch REST client behind the recall tier (#18).
//!
//! Plain HTTP over the crate's existing `reqwest` (no Elasticsearch crate:
//! the surface used is six endpoints). Index layout:
//!
//! * `{prefix}-v-{contract hash}` — one data index per embedding contract,
//!   created on first use with an explicit mapping: `embedding` is a
//!   `dense_vector` of the contract's width with cosine similarity (HNSW),
//!   `session_id` a keyword filter, `v` the document's external version.
//! * `{prefix}-meta` — one sync marker document per session. Its `_id` is
//!   the hex SHA-256 of the session id ([`marker_id`]), never the raw id: the
//!   URL layer drops `.` and `..` path segments and the engine refuses an
//!   `_id` over 512 bytes. The session id is stored in the document.
//!
//! Secrets: the API key comes from the environment variable `[recall]
//! api_key = { env = ... }` names, is sent only in the `Authorization`
//! header (marked sensitive), and appears in no error or log line: the
//! server's `error.type` and `error.reason` (and a bulk item's) are quoted
//! only after every detectable echo of the key is replaced
//! (`crate::net::scrub`, the embedders' rule). A URL that
//! carries credentials is refused at construction. With a key, the URL must be
//! `https`, or plain `http` to a loopback host (the shared rule in
//! `crate::net`), checked before the key is read; a loopback `http` client
//! with a key ignores the proxy environment. Redirects are never followed, so
//! the key is never resent to another target; a 3xx is an error that does not
//! quote the redirect target.
//!
//! Every response body is read through `crate::net::read_capped_body`, up to
//! [`RESPONSE_BODY_CAP`] (a kNN search up to [`knn_body_cap`]); a longer one
//! is an error that quotes none of it, and a body cut off mid-read is the
//! same transport error as a request that got no answer.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use parking_lot::Mutex;
use reqwest::header::{HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use reqwest::{Method, StatusCode, Url};
use serde_json::{json, Value};

use super::index::{DeleteReport, DocOp, KnnHit, RecallIndex, SyncMarker};
use super::project::{contract_hash, validate_index_prefix};
use crate::net::{scrub, transport_error, BodyReadError};
use crate::store::RecallConfig;
use crate::types::{EmbeddingContract, NodeId, SessionId, StoreError};

const DEFAULT_TIMEOUT: Duration = Duration::from_millis(5000);

/// The budget for a request whose work grows with the session: a refresh, a
/// delete-by-query over every session document, a count (#18 review M1). The
/// configured `timeout_ms` is meant for single-document writes and kNN; a
/// delete-by-query over a large session can take far longer, and timing it
/// out would leave the session stale forever while the engine keeps
/// deleting. The configured timeout still bounds connecting.
const MAINTENANCE_TIMEOUT: Duration = Duration::from_secs(300);

/// The most of a response body the tier downloads: 32 MiB (a kNN search
/// may take more, by [`knn_body_cap`]). Every body is read through
/// [`crate::net::read_capped_body`], error bodies included, so a hostile or
/// broken cluster (or a proxy in front of it) cannot stream without end into
/// memory; before, only the request timeout bounded the read (300 seconds
/// for maintenance calls). Fixed and generous: a marker, a count, a
/// delete-by-query report, a bulk response (one short item per document) or
/// an error with its stack stays far under it.
const RESPONSE_BODY_CAP: usize = 32 * 1024 * 1024;

/// Bytes of a kNN response allowed per stored vector component. An `f32`
/// printed as JSON with its separator is at most about 16 bytes
/// (`-1.2345678e-38,`), so 32 is generous.
const KNN_BYTES_PER_COMPONENT: usize = 32;

/// Bytes of a kNN response allowed per hit besides its vector: `_index`,
/// `_id`, `_score` and the canonical key.
const KNN_BYTES_PER_HIT: usize = 32 * 1024;

/// The most of a kNN response worth downloading for `k` hits of `dim`
/// components: what that many hits can legitimately take, at least
/// [`RESPONSE_BODY_CAP`]. Every hit carries its stored vector, so a large
/// `k` at a wide contract (2048 hits of 4096 components is about 80 MB as
/// Elasticsearch prints it) needs more than the fixed cap, and the bound
/// still follows what the request asked for.
fn knn_body_cap(k: usize, dim: usize) -> usize {
    dim.saturating_mul(KNN_BYTES_PER_COMPONENT)
        .saturating_add(KNN_BYTES_PER_HIT)
        .saturating_mul(k)
        .max(RESPONSE_BODY_CAP)
}

/// `num_candidates` floor for a kNN query (the issue's `max(limit * 4, 100)`).
const MIN_NUM_CANDIDATES: usize = 100;
/// Elasticsearch's ceiling for `num_candidates`.
const MAX_NUM_CANDIDATES: usize = 10_000;

pub(crate) struct ElasticRecall {
    client: reqwest::Client,
    base: Url,
    prefix: String,
    auth: Option<HeaderValue>,
    refresh: &'static str,
    /// The per-request timeout (`timeout_ms`).
    timeout: Duration,
    meta_ready: AtomicBool,
    indices_ready: Mutex<HashSet<String>>,
}

fn backend(what: &str, e: impl std::fmt::Display) -> StoreError {
    StoreError::Backend(format!("recall index: {what}: {e}"))
}

/// Should the client for `base` ignore the `HTTP_PROXY` / `HTTPS_PROXY` /
/// `ALL_PROXY` environment? Only when it carries a key over plain `http` to a
/// loopback host: a proxy would carry the request, and the key on it, off the
/// machine in clear text. `https` keeps the environment's proxies (they only
/// tunnel), and a client without a key has nothing to leak.
fn bypasses_env_proxy(keyed: bool, base: &Url) -> bool {
    keyed && crate::net::is_loopback_http(base)
}

/// Finish `builder` into the tier's client for `base`. Takes the builder so a
/// test can hand in one that already names a proxy: `no_proxy` drops those
/// and the environment's alike.
fn build_client(
    builder: reqwest::ClientBuilder,
    base: &Url,
    keyed: bool,
    timeout: Duration,
) -> Result<reqwest::Client, StoreError> {
    // No redirects: reqwest keeps `Authorization` on a same-host redirect,
    // even one that downgrades https to http, and no endpoint this client
    // calls has a legitimate redirect. A 3xx comes back to `fail`.
    let mut builder = builder
        .connect_timeout(timeout)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none());
    if bypasses_env_proxy(keyed, base) {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|e| backend("build HTTP client", e))
}

impl ElasticRecall {
    /// Build the client. No network I/O: the first request connects.
    pub(crate) fn new(cfg: &RecallConfig) -> Result<Self, StoreError> {
        validate_index_prefix(&cfg.index_prefix)?;
        let base = Url::parse(cfg.url.trim())
            .map_err(|e| StoreError::Backend(format!("recall.url is not a valid URL: {e}")))?;
        if !matches!(base.scheme(), "http" | "https") || base.cannot_be_a_base() {
            return Err(StoreError::Backend(
                "recall.url must be an http:// or https:// URL".into(),
            ));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(StoreError::Backend(
                "recall.url carries credentials; secrets are by reference only: put the API \
                 key in an environment variable and name it with recall.api_key = { env = \"...\" }"
                    .into(),
            ));
        }
        if base.query().is_some() || base.fragment().is_some() {
            return Err(StoreError::Backend(
                "recall.url must not carry a query string or fragment: it would be sent on \
                 every request and echoed in errors; secrets are by reference only, through \
                 recall.api_key = { env = \"...\" }"
                    .into(),
            ));
        }
        if cfg.timeout_ms == Some(0) {
            return Err(StoreError::Backend(
                "recall.timeout_ms must be greater than zero".into(),
            ));
        }
        // Checked before the key is read: plain http to a remote host would
        // put it on the wire in clear text. Names host and scheme only.
        if cfg.api_key.is_some() && !crate::net::may_carry_credential(&base) {
            return Err(StoreError::Backend(format!(
                "refusing to send the recall API key to {} over {}: recall.api_key is sent only \
                 over https, or over http to a loopback host (localhost, 127.0.0.0/8, ::1). Use \
                 an https recall.url, or remove recall.api_key",
                base.host_str().unwrap_or("(no host)"),
                base.scheme()
            )));
        }
        let auth = match &cfg.api_key {
            Some(secret) => {
                let mut value = HeaderValue::from_str(&format!("ApiKey {}", secret.resolve()?))
                    .map_err(|_| {
                        StoreError::Backend(format!(
                            "the API key in {} is not a valid header value",
                            secret.env
                        ))
                    })?;
                value.set_sensitive(true);
                Some(value)
            }
            None => None,
        };
        let timeout = cfg
            .timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_TIMEOUT);
        let client = build_client(
            crate::http_client::builder(),
            &base,
            auth.is_some(),
            timeout,
        )?;
        Ok(Self {
            client,
            base,
            prefix: cfg.index_prefix.clone(),
            auth,
            refresh: cfg.refresh.as_param(),
            timeout,
            meta_ready: AtomicBool::new(false),
            indices_ready: Mutex::new(HashSet::new()),
        })
    }

    /// `{meta}/_doc/{marker id}`.
    fn marker_url(&self, session: &SessionId, query: &[(&str, &str)]) -> Result<Url, StoreError> {
        let meta = self.meta_index();
        let id = marker_id(session);
        self.url(&[&meta, "_doc", &id], query)
    }

    fn meta_index(&self) -> String {
        format!("{}-meta", self.prefix)
    }

    fn data_pattern(&self) -> String {
        format!("{}-v-*", self.prefix)
    }

    /// `base/segment/segment…`, each segment percent-encoded.
    fn url(&self, segments: &[&str], query: &[(&str, &str)]) -> Result<Url, StoreError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| backend("build URL", "base URL cannot take a path"))?
            .pop_if_empty()
            .extend(segments);
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query {
                pairs.append_pair(k, v);
            }
        }
        Ok(url)
    }

    /// Send one request; the body comes back as JSON (`Null` when empty).
    async fn send(
        &self,
        what: &str,
        method: Method,
        url: Url,
        body: Option<Body>,
    ) -> Result<(StatusCode, Value), StoreError> {
        self.send_within(what, method, url, body, None, RESPONSE_BODY_CAP)
            .await
    }

    /// [`Self::send`] with the maintenance budget instead of the per-request
    /// timeout.
    async fn send_maintenance(
        &self,
        what: &str,
        method: Method,
        url: Url,
        body: Option<Body>,
    ) -> Result<(StatusCode, Value), StoreError> {
        let budget = MAINTENANCE_TIMEOUT.max(self.timeout);
        self.send_within(what, method, url, body, Some(budget), RESPONSE_BODY_CAP)
            .await
    }

    async fn send_within(
        &self,
        what: &str,
        method: Method,
        url: Url,
        body: Option<Body>,
        timeout: Option<Duration>,
        cap: usize,
    ) -> Result<(StatusCode, Value), StoreError> {
        let mut req = self.client.request(method, url);
        if let Some(timeout) = timeout {
            req = req.timeout(timeout);
        }
        if let Some(auth) = &self.auth {
            req = req.header(AUTHORIZATION, auth.clone());
        }
        req = match body {
            Some(Body::Json(v)) => req.json(&v),
            Some(Body::NdJson(text)) => req.header(CONTENT_TYPE, "application/x-ndjson").body(text),
            None => req,
        };
        let resp = req
            .send()
            .await
            .map_err(|e| backend(what, transport_error(&e)))?;
        let status = resp.status();
        let bytes = crate::net::read_capped_body(resp, cap)
            .await
            .map_err(|e| match e {
                // A transport failure mid-body is a transport failure like
                // one before the status line: the same error.
                BodyReadError::Cut(e) => backend(what, transport_error(&e)),
                // Neither the body nor the key is quoted.
                BodyReadError::TooLarge => backend(
                    what,
                    format!(
                        "HTTP {status}: response body over {cap} bytes; refusing it (body not \
                         shown)"
                    ),
                ),
            })?;
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };
        Ok((status, value))
    }

    fn error_type(body: &Value) -> &str {
        body["error"]["type"].as_str().unwrap_or("")
    }

    /// The API key this client sends, if any.
    fn api_key(&self) -> Option<&str> {
        self.auth
            .as_ref()
            .and_then(|auth| auth.as_bytes().strip_prefix(b"ApiKey "))
            .and_then(|key| std::str::from_utf8(key).ok())
    }

    /// `text` from the server, cut and with every detectable echo of the API
    /// key replaced ([`scrub::quotable_body`], whose doc lists what is
    /// caught), before it is quoted into an error: a cluster or a proxy in
    /// front of it may echo the key it refused, and these errors reach logs
    /// and MCP receipts.
    fn quotable(&self, text: &str) -> String {
        scrub::quotable_body(text, self.api_key(), false)
    }

    fn fail(&self, what: &str, status: StatusCode, body: &Value) -> StoreError {
        if status.is_redirection() {
            // Neither the body nor `Location` is quoted: a redirect target can
            // carry a signed URL or a key in its query.
            return backend(
                what,
                format!(
                    "HTTP {status}: redirect not followed (the redirect target is not shown); \
                     point recall.url at the cluster itself"
                ),
            );
        }
        let reason = body["error"]["reason"].as_str().unwrap_or("");
        let detail = self.quotable(&format!("{} {reason}", Self::error_type(body)));
        backend(what, format!("HTTP {status} {detail}"))
    }

    /// Create `index` with `body` unless it exists.
    async fn create_index(&self, index: &str, body: Value) -> Result<(), StoreError> {
        let url = self.url(&[index], &[])?;
        let (status, resp) = self
            .send("create index", Method::PUT, url, Some(Body::Json(body)))
            .await?;
        if status.is_success() || Self::error_type(&resp) == "resource_already_exists_exception" {
            Ok(())
        } else {
            Err(self.fail("create index", status, &resp))
        }
    }

    fn bulk_body(&self, ops: &[DocOp]) -> Result<String, StoreError> {
        let mut out = String::new();
        for op in ops {
            let index = self.index_name(op.contract());
            let id = op.id().0.to_string();
            let (action, version, doc) = match op {
                DocOp::Index { version, doc, .. } => ("index", *version, Some(doc)),
                DocOp::Delete { version, .. } => ("delete", *version, None),
            };
            let mut meta = json!({ "_index": index, "_id": id });
            if let Some(v) = version {
                meta["version"] = json!(v);
                meta["version_type"] = json!("external");
            }
            out.push_str(&json!({ action: meta }).to_string());
            out.push('\n');
            if let Some(doc) = doc {
                out.push_str(
                    &serde_json::to_string(doc).map_err(|e| backend("encode document", e))?,
                );
                out.push('\n');
            }
        }
        Ok(out)
    }

    /// Delete what `query` matches in every data index.
    ///
    /// The engine deletes from its last-refresh search snapshot, so the
    /// caller refreshes first ([`RecallIndex::refresh`]); `refresh=true` here
    /// only makes the deletes themselves visible afterwards. A document
    /// rewritten between the snapshot and its delete is skipped and counted
    /// in `version_conflicts`, which is returned for the caller to act on.
    async fn delete_by_query(&self, what: &str, query: Value) -> Result<DeleteReport, StoreError> {
        let pattern = self.data_pattern();
        let url = self.url(
            &[&pattern, "_delete_by_query"],
            &[
                ("conflicts", "proceed"),
                ("refresh", "true"),
                ("allow_no_indices", "true"),
                ("ignore_unavailable", "true"),
            ],
        )?;
        let (status, resp) = self
            .send_maintenance(
                what,
                Method::POST,
                url,
                Some(Body::Json(json!({ "query": query }))),
            )
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(DeleteReport::default());
        }
        if !status.is_success() {
            return Err(self.fail(what, status, &resp));
        }
        if let Some(failures) = resp["failures"].as_array()
            && !failures.is_empty()
        {
            return Err(backend(
                what,
                format!("{} documents failed to delete", failures.len()),
            ));
        }
        Ok(DeleteReport {
            deleted: resp["deleted"].as_u64().unwrap_or(0),
            version_conflicts: resp["version_conflicts"].as_u64().unwrap_or(0),
        })
    }

    /// The session filter every session-scoped query uses.
    fn session_filter(session: &SessionId) -> Value {
        json!({ "term": { "session_id": session.0 } })
    }
}

/// The marker document's `_id` for `session`: hex SHA-256 of the session id.
pub(crate) fn marker_id(session: &SessionId) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(session.0.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The stored vector from a hit's `_source`, when the engine returned one
/// (a cluster that excludes vectors from `_source` returns none).
fn stored_vector(v: &Value) -> Option<Vec<f32>> {
    v.as_array()?
        .iter()
        .map(|x| x.as_f64().map(|f| f as f32))
        .collect()
}

enum Body {
    Json(Value),
    NdJson(String),
}

#[async_trait]
impl RecallIndex for ElasticRecall {
    fn index_name(&self, contract: &EmbeddingContract) -> String {
        format!("{}-v-{}", self.prefix, contract_hash(contract))
    }

    async fn provision(&self) -> Result<(), StoreError> {
        if self.meta_ready.load(Ordering::Acquire) {
            return Ok(());
        }
        self.create_index(
            &self.meta_index(),
            json!({
                "mappings": {
                    "dynamic": "strict",
                    "properties": {
                        "synced_epoch": { "type": "long" },
                        "session_id": { "type": "keyword" }
                    }
                }
            }),
        )
        .await?;
        self.meta_ready.store(true, Ordering::Release);
        Ok(())
    }

    async fn ensure_index(&self, contract: &EmbeddingContract) -> Result<(), StoreError> {
        let name = self.index_name(contract);
        if self.indices_ready.lock().contains(&name) {
            return Ok(());
        }
        self.create_index(
            &name,
            json!({
                "mappings": {
                    "dynamic": "strict",
                    "_meta": {
                        "lambo_contract": {
                            "kind": contract.kind,
                            "model": contract.model,
                            "dim": contract.dim,
                        }
                    },
                    "properties": {
                        "session_id": { "type": "keyword" },
                        "node_id": { "type": "keyword" },
                        "canonical_key": { "type": "keyword" },
                        "content": { "type": "text" },
                        "concept_type": { "type": "keyword" },
                        "created_at": { "type": "date" },
                        "v": { "type": "long" },
                        "embedding": {
                            "type": "dense_vector",
                            "dims": contract.dim,
                            "index": true,
                            "similarity": "cosine",
                            // Pinned (#18 review M3): plain float HNSW. Left
                            // unset, 8.14+ defaults to int8_hnsw and 9.1+ to
                            // bbq_hnsw at 384+ dims, both quantized.
                            "index_options": { "type": "hnsw" }
                        }
                    }
                }
            }),
        )
        .await?;
        self.indices_ready.lock().insert(name);
        Ok(())
    }

    async fn bulk(&self, ops: &[DocOp]) -> Result<(), StoreError> {
        if ops.is_empty() {
            return Ok(());
        }
        let body = self.bulk_body(ops)?;
        let url = self.url(&["_bulk"], &[("refresh", self.refresh)])?;
        let (status, resp) = self
            .send("bulk write", Method::POST, url, Some(Body::NdJson(body)))
            .await?;
        if !status.is_success() {
            return Err(self.fail("bulk write", status, &resp));
        }
        if resp["errors"].as_bool() != Some(true) {
            return Ok(());
        }
        let items = resp["items"].as_array().cloned().unwrap_or_default();
        for item in &items {
            let Some((action, result)) = item.as_object().and_then(|o| o.iter().next()) else {
                continue;
            };
            let code = result["status"].as_u64().unwrap_or(0);
            let accepted = (200..300).contains(&code)
                // A newer write already holds the document: the index is ahead.
                || code == 409
                // Deleting what is not there (replay, or never indexed).
                || (action == "delete" && code == 404);
            if !accepted {
                return Err(backend(
                    "bulk write",
                    self.quotable(&format!(
                        "{action} {} failed: HTTP {code} {}",
                        result["_id"].as_str().unwrap_or("?"),
                        result["error"]["type"].as_str().unwrap_or("")
                    )),
                ));
            }
        }
        Ok(())
    }

    async fn refresh(&self) -> Result<(), StoreError> {
        let pattern = self.data_pattern();
        let url = self.url(
            &[&pattern, "_refresh"],
            &[("allow_no_indices", "true"), ("ignore_unavailable", "true")],
        )?;
        let (status, resp) = self
            .send_maintenance("refresh", Method::POST, url, None)
            .await?;
        if status.is_success() || status == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(self.fail("refresh", status, &resp))
        }
    }

    async fn delete_ids(&self, ids: &[NodeId]) -> Result<DeleteReport, StoreError> {
        if ids.is_empty() {
            return Ok(DeleteReport::default());
        }
        let values: Vec<String> = ids.iter().map(|id| id.0.to_string()).collect();
        self.delete_by_query("delete by id", json!({ "ids": { "values": values } }))
            .await
    }

    async fn delete_session_docs(
        &self,
        session: &SessionId,
        below: Option<u64>,
    ) -> Result<DeleteReport, StoreError> {
        let mut filter = vec![Self::session_filter(session)];
        if let Some(below) = below {
            filter.push(json!({ "range": { "v": { "lt": below } } }));
        }
        self.delete_by_query(
            "delete session documents",
            json!({ "bool": { "filter": filter } }),
        )
        .await
    }

    async fn count_session_docs(&self, session: &SessionId) -> Result<u64, StoreError> {
        let pattern = self.data_pattern();
        let url = self.url(
            &[&pattern, "_count"],
            &[("allow_no_indices", "true"), ("ignore_unavailable", "true")],
        )?;
        let (status, resp) = self
            .send_maintenance(
                "count session documents",
                Method::POST,
                url,
                Some(Body::Json(
                    json!({ "query": Self::session_filter(session) }),
                )),
            )
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(0);
        }
        if !status.is_success() {
            return Err(self.fail("count session documents", status, &resp));
        }
        resp["count"]
            .as_u64()
            .ok_or_else(|| backend("count session documents", "response without a count"))
    }

    async fn knn(
        &self,
        contract: &EmbeddingContract,
        session: &SessionId,
        probe: &[f32],
        k: usize,
    ) -> Result<Vec<KnnHit>, StoreError> {
        let index = self.index_name(contract);
        let url = self.url(&[&index, "_search"], &[])?;
        let num_candidates = (k * 4).clamp(MIN_NUM_CANDIDATES, MAX_NUM_CANDIDATES).max(k);
        let body = json!({
            "knn": {
                "field": "embedding",
                "query_vector": probe,
                "k": k,
                "num_candidates": num_candidates,
                "filter": Self::session_filter(session)
            },
            "size": k,
            // The stored vector rides along so the tier re-ranks exactly.
            "_source": ["canonical_key", "embedding"]
        });
        let cap = knn_body_cap(k, contract.dim);
        let (status, resp) = self
            .send_within(
                "knn search",
                Method::POST,
                url,
                Some(Body::Json(body)),
                None,
                cap,
            )
            .await?;
        if status == StatusCode::NOT_FOUND && Self::error_type(&resp) == "index_not_found_exception"
        {
            // No vector of this contract was ever mirrored.
            return Ok(Vec::new());
        }
        if !status.is_success() {
            return Err(self.fail("knn search", status, &resp));
        }
        let hits = resp["hits"]["hits"].as_array().cloned().unwrap_or_default();
        hits.iter()
            .map(|h| {
                let id = h["_id"]
                    .as_str()
                    .and_then(|s| uuid::Uuid::parse_str(s).ok())
                    .ok_or_else(|| backend("knn search", "hit without a node id"))?;
                let score = h["_score"]
                    .as_f64()
                    .ok_or_else(|| backend("knn search", "hit without a score"))?;
                Ok(KnnHit {
                    id: NodeId(id),
                    // `cosine` similarity scores `(1 + cos) / 2`; map back to
                    // the cosine every other vector source returns.
                    cosine: 2.0 * score - 1.0,
                    canonical_key: h["_source"]["canonical_key"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    embedding: stored_vector(&h["_source"]["embedding"]),
                })
            })
            .collect()
    }

    async fn read_marker(&self, session: &SessionId) -> Result<Option<SyncMarker>, StoreError> {
        let url = self.marker_url(session, &[])?;
        let (status, resp) = self.send("read marker", Method::GET, url, None).await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(self.fail("read marker", status, &resp));
        }
        if resp["found"].as_bool() != Some(true) {
            return Ok(None);
        }
        serde_json::from_value(resp["_source"].clone())
            .map(Some)
            .map_err(|e| backend("read marker", e))
    }

    async fn write_marker(
        &self,
        session: &SessionId,
        marker: SyncMarker,
        version: Option<u64>,
    ) -> Result<(), StoreError> {
        self.provision().await?;
        let version_text = version.map(|v| v.to_string());
        let mut query = vec![("refresh", self.refresh)];
        if let Some(v) = &version_text {
            query.push(("version", v.as_str()));
            query.push(("version_type", "external"));
        }
        let url = self.marker_url(session, &query)?;
        let mut body = serde_json::to_value(marker).map_err(|e| backend("encode marker", e))?;
        body["session_id"] = json!(session.0);
        let (status, resp) = self
            .send("write marker", Method::PUT, url, Some(Body::Json(body)))
            .await?;
        if status.is_success() || status == StatusCode::CONFLICT {
            Ok(())
        } else {
            Err(self.fail("write marker", status, &resp))
        }
    }

    async fn delete_marker(&self, session: &SessionId) -> Result<(), StoreError> {
        let url = self.marker_url(session, &[("refresh", "true")])?;
        let (status, resp) = self
            .send("delete marker", Method::DELETE, url, None)
            .await?;
        if status.is_success() || status == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(self.fail("delete marker", status, &resp))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{RecallKind, RecallRefresh, SecretRef};
    use httpmock::prelude::*;

    fn cfg(url: &str) -> RecallConfig {
        RecallConfig {
            kind: RecallKind::Elastic,
            url: url.into(),
            api_key: None,
            index_prefix: "lambo".into(),
            refresh: RecallRefresh::False,
            timeout_ms: Some(2000),
        }
    }

    fn contract() -> EmbeddingContract {
        EmbeddingContract {
            kind: "fixture".into(),
            model: None,
            dim: 2,
        }
    }

    fn doc(id: NodeId, v: u64) -> super::super::index::IndexDoc {
        super::super::index::IndexDoc {
            session_id: "s".into(),
            node_id: id.0.to_string(),
            canonical_key: "k".into(),
            content: "c".into(),
            concept_type: "entity".into(),
            created_at: crate::time::Timestamp::now(),
            embedding: vec![1.0, 0.0],
            v,
        }
    }

    #[test]
    fn construction_refuses_credentials_bad_urls_and_bad_prefixes() {
        let err = ElasticRecall::new(&cfg("https://user:pw@es.example.com"))
            .err()
            .unwrap();
        assert!(err.to_string().contains("by reference only"), "{err}");
        assert!(!err.to_string().contains("pw"), "never echo a credential");
        assert!(ElasticRecall::new(&cfg("ftp://es.example.com")).is_err());
        assert!(ElasticRecall::new(&cfg("not a url")).is_err());
        let mut bad = cfg("http://127.0.0.1:9200");
        bad.index_prefix = "Upper".into();
        assert!(ElasticRecall::new(&bad).is_err());
        let mut missing = cfg("http://127.0.0.1:9200");
        missing.api_key = Some(SecretRef {
            env: "LAMBO_TEST_RECALL_UNSET_VAR".into(),
        });
        let _env = crate::test_util::env_lock();
        let err = ElasticRecall::new(&missing).err().unwrap();
        assert!(
            err.to_string().contains("LAMBO_TEST_RECALL_UNSET_VAR"),
            "{err}"
        );
    }

    /// L3: a query string or fragment on the base URL would ride on every
    /// request and be echoed in error text (a credential there would pass
    /// the `user:pass@` check), and a zero timeout fails every request at
    /// once. Both are refused at construction, without echoing the URL.
    #[test]
    fn construction_refuses_a_query_a_fragment_and_a_zero_timeout() {
        for url in [
            "http://127.0.0.1:9200/?pretty=true",
            "http://127.0.0.1:9200/#frag",
            "http://127.0.0.1:9200?x=y",
        ] {
            let err = ElasticRecall::new(&cfg(url)).err().expect(url);
            assert!(err.to_string().contains("query string"), "{url}: {err}");
            assert!(!err.to_string().contains("pretty"), "never echo the query");
        }
        let mut zero = cfg("http://127.0.0.1:9200");
        zero.timeout_ms = Some(0);
        let err = ElasticRecall::new(&zero).err().unwrap();
        assert!(err.to_string().contains("timeout_ms"), "{err}");
        ElasticRecall::new(&cfg("http://127.0.0.1:9200/es/")).expect("a path is fine");
    }

    /// A config with an API key read from `var`.
    fn keyed(url: &str, var: &str) -> RecallConfig {
        let mut c = cfg(url);
        c.api_key = Some(SecretRef { env: var.into() });
        c
    }

    /// Pre-existing security defect (found in #233 review): the tier sent
    /// `Authorization: ApiKey` over any URL, so plain http to a remote host
    /// put the key on the wire in clear text. A key now needs https or http
    /// to a loopback host, the embedders' rule; the refusal names host and
    /// scheme, never the key. Without a key, plain http stays allowed.
    ///
    /// Mutation: drop the `may_carry_credential` check -> red.
    #[test]
    fn a_key_is_sent_only_over_https_or_loopback_http() {
        const VAR: &str = "LAMBO_TEST_RECALL_TRANSPORT";
        let fake = format!("fake-{}-{}", "recall", "transport-xyzzy");
        let env = crate::test_util::env_lock();
        env.set(VAR, &fake);
        for url in [
            "http://my-cluster.es.example.com:9200",
            "http://10.0.0.5:9200",
        ] {
            let err = ElasticRecall::new(&keyed(url, VAR)).err().expect(url);
            let text = err.to_string();
            assert!(
                text.contains("refusing to send the recall API key"),
                "{text}"
            );
            assert!(text.contains("over http"), "names the scheme: {text}");
            let host = Url::parse(url).unwrap().host_str().unwrap().to_string();
            assert!(text.contains(&host), "names the host: {text}");
            assert!(!text.contains(&fake), "never echo the key: {text}");
        }
        for url in [
            "https://my-cluster.es.example.com",
            "http://127.0.0.1:9200",
            "http://localhost:9200",
            "http://[::1]:9200",
        ] {
            ElasticRecall::new(&keyed(url, VAR)).unwrap_or_else(|e| panic!("{url}: {e}"));
        }
        drop(env);
        ElasticRecall::new(&cfg("http://my-cluster.es.example.com:9200"))
            .expect("no key, so plain http to a remote host carries nothing secret");
    }

    /// Pre-existing security defect (found in #233 review): the client used
    /// reqwest's default redirect policy and followed a 3xx with the key
    /// attached. A redirect is now an error, the target is never requested,
    /// and the error quotes neither the target nor the key.
    ///
    /// Mutation: restore the default redirect policy -> red.
    #[tokio::test]
    async fn a_redirect_is_not_followed_and_does_not_resend_the_key() {
        const VAR: &str = "LAMBO_TEST_RECALL_REDIRECT";
        let fake = format!("fake-{}-{}", "recall", "redirect-xyzzy");
        let server = MockServer::start_async().await;
        let target = server
            .mock_async(|when, then| {
                when.path("/elsewhere");
                then.status(404).json_body(json!({ "found": false }));
            })
            .await;
        let redirect = server
            .mock_async(|when, then| {
                when.method(GET).path(format!(
                    "/lambo-meta/_doc/{}",
                    marker_id(&SessionId::new("s"))
                ));
                then.status(302)
                    .header("location", server.url("/elsewhere?sig=signed-target-xyzzy"))
                    .json_body(json!({ "error": { "reason": "moved, see signed-target-xyzzy" } }));
            })
            .await;
        let index = {
            let env = crate::test_util::env_lock();
            env.set(VAR, &fake);
            ElasticRecall::new(&keyed(&server.base_url(), VAR)).unwrap()
        };
        let err = index
            .read_marker(&SessionId::new("s"))
            .await
            .expect_err("a 3xx is an error, not a followed redirect");
        let text = err.to_string();
        assert!(text.contains("redirect not followed"), "{text}");
        assert!(!text.contains("signed-target-xyzzy"), "no target: {text}");
        assert!(!text.contains("elsewhere"), "no target: {text}");
        assert!(!text.contains(&fake), "no key: {text}");
        redirect.assert_calls_async(1).await;
        target.assert_calls_async(0).await;
    }

    /// Mutation: make `bypasses_env_proxy` always false, or ignore `keyed`
    /// -> red.
    #[test]
    fn only_a_keyed_loopback_http_client_ignores_env_proxies() {
        for s in [
            "http://127.0.0.1:9200",
            "http://localhost:9200",
            "http://[::1]:9200",
        ] {
            let base = Url::parse(s).unwrap();
            assert!(bypasses_env_proxy(true, &base), "{s}");
            assert!(!bypasses_env_proxy(false, &base), "no key: {s}");
        }
        for s in [
            "https://127.0.0.1:9200",
            "https://my-cluster.es.example.com",
        ] {
            assert!(!bypasses_env_proxy(true, &Url::parse(s).unwrap()), "{s}");
        }
    }

    /// A keyed loopback client reaches the cluster even when a proxy is set,
    /// and the same client without a key goes through that proxy (here a
    /// closed port, so it fails). The proxy is set on the builder rather
    /// than through `HTTP_PROXY`: `no_proxy` clears both alike (it empties
    /// the builder's proxies and turns off the system ones), and a process
    /// variable would leak into tests running in parallel.
    ///
    /// Mutation: drop `builder.no_proxy()` from `build_client` -> red.
    #[tokio::test]
    async fn a_keyed_loopback_client_skips_a_configured_proxy() {
        let server = MockServer::start_async().await;
        let mock = server
            .mock_async(|when, then| {
                when.method(GET).path("/");
                then.status(200).json_body(json!({ "ok": true }));
            })
            .await;
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("http://{}", dead.local_addr().unwrap());
        drop(dead);
        let base = Url::parse(&server.base_url()).unwrap();
        let client = |keyed| {
            let proxied = crate::http_client::builder().proxy(reqwest::Proxy::all(&proxy).unwrap());
            build_client(proxied, &base, keyed, Duration::from_secs(2)).unwrap()
        };
        let resp = client(true)
            .get(base.clone())
            .send()
            .await
            .expect("a keyed loopback client goes direct");
        assert!(resp.status().is_success());
        mock.assert_async().await;
        client(false)
            .get(base.clone())
            .send()
            .await
            .expect_err("without a key the proxy (a closed port) is used");
        mock.assert_calls_async(1).await;
    }

    /// Pre-existing (found in #233 review): the tier quoted `error.reason`
    /// verbatim, so a cluster or proxy echoing the refused key put it in the
    /// error. With a key set every detectable echo (raw, JSON-escaped,
    /// percent-encoded, a run of 8 or more of its bytes) is replaced; the
    /// rest of the reason is kept, and without a key it is unchanged.
    ///
    /// Mutation: quote `reason` without `quotable` -> red.
    #[tokio::test]
    async fn an_error_reason_echoing_the_key_never_carries_it() {
        const VAR: &str = "LAMBO_TEST_RECALL_SCRUB";
        let fake = format!("fake-{}-{}", "recall", "scrub-key-xyzzy");
        let masked = format!("{}...", &fake[..12]);
        let reason =
            format!("unable to authenticate with provided credentials [{fake}] ({masked})");
        let server = MockServer::start_async().await;
        server
            .mock_async(|when, then| {
                when.method(GET).path(format!(
                    "/lambo-meta/_doc/{}",
                    marker_id(&SessionId::new("s"))
                ));
                then.status(401).json_body(json!({
                    "error": { "type": "security_exception", "reason": reason.clone() }
                }));
            })
            .await;
        let keyed_index = {
            let env = crate::test_util::env_lock();
            env.set(VAR, &fake);
            ElasticRecall::new(&keyed(&server.base_url(), VAR)).unwrap()
        };
        let text = keyed_index
            .read_marker(&SessionId::new("s"))
            .await
            .expect_err("a 401 is an error")
            .to_string();
        assert!(!text.contains("xyzzy"), "no echo of the key: {text}");
        assert!(!text.contains(&fake[..12]), "no masked echo: {text}");
        assert!(text.contains(scrub::TOKEN_NOT_SHOWN), "{text}");
        assert!(
            text.contains("HTTP 401 Unauthorized security_exception unable to authenticate"),
            "the rest of the reason is kept: {text}"
        );

        let open_index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let text = open_index
            .read_marker(&SessionId::new("s"))
            .await
            .expect_err("a 401 is an error")
            .to_string();
        assert!(text.contains(&reason), "no key, nothing to scrub: {text}");
    }

    #[tokio::test]
    async fn the_api_key_rides_the_authorization_header() {
        let server = MockServer::start_async().await;
        let mock = server
            .mock_async(|when, then| {
                when.method(GET)
                    .path(format!(
                        "/lambo-meta/_doc/{}",
                        marker_id(&SessionId::new("s"))
                    ))
                    .header("authorization", "ApiKey fake");
                then.status(404).json_body(json!({ "found": false }));
            })
            .await;
        let mut c = cfg(&server.base_url());
        c.api_key = Some(SecretRef {
            env: "LAMBO_TEST_RECALL_AUTH".into(),
        });
        let index = {
            let env = crate::test_util::env_lock();
            env.set("LAMBO_TEST_RECALL_AUTH", "fake");
            ElasticRecall::new(&c).unwrap()
        };
        assert_eq!(index.read_marker(&SessionId::new("s")).await.unwrap(), None);
        mock.assert_async().await;
    }

    #[tokio::test]
    async fn bulk_writes_ndjson_at_external_versions_and_accepts_conflicts() {
        let server = MockServer::start_async().await;
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let (a, b) = (NodeId::new(), NodeId::new());
        let name = index.index_name(&contract());
        let mock = server
            .mock_async(|when, then| {
                when.method(POST)
                    .path("/_bulk")
                    .query_param("refresh", "false")
                    .header("content-type", "application/x-ndjson")
                    .body_includes("\"version_type\":\"external\"")
                    .body_includes(format!("\"_index\":\"{name}\""))
                    .body_includes("\"version\":4294967297");
                then.status(200).json_body(json!({
                    "errors": true,
                    "items": [
                        { "index": { "_id": a.0.to_string(), "status": 409,
                                     "error": { "type": "version_conflict_engine_exception" } } },
                        { "delete": { "_id": b.0.to_string(), "status": 404, "result": "not_found" } }
                    ]
                }));
            })
            .await;
        let v = (1u64 << 32) | 1;
        let version = Some(v);
        index
            .bulk(&[
                DocOp::Index {
                    contract: contract(),
                    id: a,
                    version,
                    doc: doc(a, v),
                },
                DocOp::Delete {
                    contract: contract(),
                    id: b,
                    version,
                },
            ])
            .await
            .expect("a conflict and an absent delete are success");
        mock.assert_async().await;
        let body = index
            .bulk_body(&[DocOp::Delete {
                contract: contract(),
                id: b,
                version: None,
            }])
            .unwrap();
        assert_eq!(body.lines().count(), 1, "a delete has no source line");
        assert!(
            !body.contains("version"),
            "an unleased write is unversioned"
        );
    }

    #[tokio::test]
    async fn a_rejected_bulk_item_fails_the_write() {
        let server = MockServer::start_async().await;
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let a = NodeId::new();
        server
            .mock_async(|when, then| {
                when.method(POST).path("/_bulk");
                then.status(200).json_body(json!({
                    "errors": true,
                    "items": [ { "index": { "_id": a.0.to_string(), "status": 400,
                                            "error": { "type": "mapper_parsing_exception" } } } ]
                }));
            })
            .await;
        let err = index
            .bulk(&[DocOp::Index {
                contract: contract(),
                id: a,
                version: Some(5),
                doc: doc(a, 5),
            }])
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("mapper_parsing_exception"),
            "{err}"
        );
        assert!(err.to_string().contains(&a.0.to_string()), "{err}");
    }

    #[tokio::test]
    async fn knn_filters_by_session_and_maps_scores_to_cosine() {
        let server = MockServer::start_async().await;
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let name = index.index_name(&contract());
        let hit = NodeId::new();
        let mock = server
            .mock_async(|when, then| {
                when.method(POST)
                    .path(format!("/{name}/_search"))
                    .json_body_includes(
                        json!({
                            "knn": {
                                "field": "embedding",
                                "k": 3,
                                "num_candidates": 100,
                                "filter": { "term": { "session_id": "s" } }
                            },
                            "size": 3,
                            "_source": ["canonical_key", "embedding"]
                        })
                        .to_string(),
                    );
                then.status(200).json_body(json!({
                    "hits": { "hits": [
                        { "_id": hit.0.to_string(), "_score": 0.75,
                          "_source": { "canonical_key": "key", "embedding": [0.5, 0.25] } }
                    ] }
                }));
            })
            .await;
        let hits = index
            .knn(&contract(), &SessionId::new("s"), &[1.0, 0.0], 3)
            .await
            .unwrap();
        mock.assert_async().await;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, hit);
        assert!((hits[0].cosine - 0.5).abs() < 1e-12, "(1 + cos) / 2 = 0.75");
        assert_eq!(hits[0].canonical_key, "key");
        assert_eq!(
            hits[0].embedding,
            Some(vec![0.5, 0.25]),
            "the stored vector"
        );
    }

    #[tokio::test]
    async fn knn_on_a_missing_index_is_empty_and_other_errors_are_errors() {
        let server = MockServer::start_async().await;
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let name = index.index_name(&contract());
        let missing = server
            .mock_async(|when, then| {
                when.method(POST).path(format!("/{name}/_search"));
                then.status(404)
                    .json_body(json!({ "error": { "type": "index_not_found_exception" } }));
            })
            .await;
        let hits = index
            .knn(&contract(), &SessionId::new("s"), &[1.0, 0.0], 3)
            .await
            .unwrap();
        assert!(hits.is_empty());
        missing.delete_async().await;
        server
            .mock_async(|when, then| {
                when.method(POST).path(format!("/{name}/_search"));
                then.status(503)
                    .json_body(json!({ "error": { "type": "cluster_block_exception" } }));
            })
            .await;
        let err = index
            .knn(&contract(), &SessionId::new("s"), &[1.0, 0.0], 3)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("503"), "{err}");
    }

    #[tokio::test]
    async fn markers_are_versioned_and_keyed_by_the_hashed_session_id() {
        let server = MockServer::start_async().await;
        let path = format!("/lambo-meta/_doc/{}", marker_id(&SessionId::new("a/b c")));
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let create = server
            .mock_async(|when, then| {
                when.method(PUT).path("/lambo-meta");
                then.status(400)
                    .json_body(json!({ "error": { "type": "resource_already_exists_exception" } }));
            })
            .await;
        let put = server
            .mock_async(|when, then| {
                when.method(PUT)
                    .path(&path)
                    .query_param("version", "9")
                    .query_param("version_type", "external")
                    .json_body(json!({ "synced_epoch": 3, "session_id": "a/b c" }));
                then.status(409)
                    .json_body(json!({ "error": { "type": "version_conflict_engine_exception" } }));
            })
            .await;
        let sid = SessionId::new("a/b c");
        index
            .write_marker(&sid, SyncMarker { synced_epoch: 3 }, Some(9))
            .await
            .expect("a newer marker already there is success");
        index
            .write_marker(&sid, SyncMarker { synced_epoch: 3 }, Some(9))
            .await
            .unwrap();
        put.assert_calls_async(2).await;
        create.assert_calls_async(1).await;

        let get = server
            .mock_async(|when, then| {
                when.method(GET).path(&path);
                then.status(200)
                    .json_body(json!({ "found": true, "_source": { "synced_epoch": 3 } }));
            })
            .await;
        assert_eq!(
            index.read_marker(&sid).await.unwrap(),
            Some(SyncMarker { synced_epoch: 3 })
        );
        get.assert_async().await;
    }

    /// L1: the marker's `_id` is the SHA-256 of the session id, so a session
    /// id the URL layer would rewrite (`.` and `..` are dropped as path
    /// segments) or one past the engine's 512-byte `_id` limit still has a
    /// marker of its own. The session id rides in the body.
    #[tokio::test]
    async fn the_marker_id_is_the_hashed_session_id() {
        use sha2::{Digest, Sha256};
        let server = MockServer::start_async().await;
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        server
            .mock_async(|when, then| {
                when.method(PUT).path("/lambo-meta");
                then.status(200).json_body(json!({ "acknowledged": true }));
            })
            .await;
        let long = "x".repeat(600);
        for raw in ["..", ".", long.as_str()] {
            let hex: String = Sha256::digest(raw.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let put = server
                .mock_async(|when, then| {
                    when.method(PUT)
                        .path(format!("/lambo-meta/_doc/{hex}"))
                        .json_body(json!({ "synced_epoch": 4, "session_id": raw }));
                    then.status(201).json_body(json!({ "result": "created" }));
                })
                .await;
            let get = server
                .mock_async(|when, then| {
                    when.method(GET).path(format!("/lambo-meta/_doc/{hex}"));
                    then.status(200).json_body(json!({
                        "found": true,
                        "_source": { "synced_epoch": 4, "session_id": raw }
                    }));
                })
                .await;
            let sid = SessionId::new(raw);
            index
                .write_marker(&sid, SyncMarker { synced_epoch: 4 }, Some(1))
                .await
                .unwrap();
            assert_eq!(
                index.read_marker(&sid).await.unwrap(),
                Some(SyncMarker { synced_epoch: 4 })
            );
            put.assert_async().await;
            get.assert_async().await;
        }
    }

    #[tokio::test]
    async fn session_deletes_go_by_query_and_report_failures() {
        let server = MockServer::start_async().await;
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let ok = server
            .mock_async(|when, then| {
                when.method(POST)
                    .path("/lambo-v-*/_delete_by_query")
                    .query_param("conflicts", "proceed")
                    .json_body_includes(
                        json!({ "query": { "bool": { "filter": [
                            { "term": { "session_id": "s" } },
                            { "range": { "v": { "lt": 12 } } }
                        ] } } })
                        .to_string(),
                    );
                then.status(200)
                    .json_body(json!({ "deleted": 2, "version_conflicts": 1, "failures": [] }));
            })
            .await;
        let report = index
            .delete_session_docs(&SessionId::new("s"), Some(12))
            .await
            .unwrap();
        assert_eq!(
            report,
            DeleteReport {
                deleted: 2,
                version_conflicts: 1
            },
            "conflicts are reported, not swallowed"
        );
        ok.assert_async().await;
        ok.delete_async().await;
        server
            .mock_async(|when, then| {
                when.method(POST).path("/lambo-v-*/_delete_by_query");
                then.status(200)
                    .json_body(json!({ "deleted": 0, "failures": [ { "cause": {} } ] }));
            })
            .await;
        let err = index
            .delete_session_docs(&SessionId::new("s"), None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("failed to delete"), "{err}");
    }

    /// H1: the refresh a sweep makes first, and the count an erase confirms
    /// with, both cover every data index and tolerate there being none.
    #[tokio::test]
    async fn refresh_and_count_cover_every_data_index() {
        let server = MockServer::start_async().await;
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let refresh = server
            .mock_async(|when, then| {
                when.method(POST)
                    .path("/lambo-v-*/_refresh")
                    .query_param("allow_no_indices", "true")
                    .query_param("ignore_unavailable", "true");
                then.status(200).json_body(json!({ "_shards": {} }));
            })
            .await;
        index.refresh().await.unwrap();
        refresh.assert_async().await;

        let count = server
            .mock_async(|when, then| {
                when.method(POST)
                    .path("/lambo-v-*/_count")
                    .query_param("allow_no_indices", "true")
                    .json_body(json!({ "query": { "term": { "session_id": "s" } } }));
                then.status(200).json_body(json!({ "count": 3 }));
            })
            .await;
        assert_eq!(
            index
                .count_session_docs(&SessionId::new("s"))
                .await
                .unwrap(),
            3
        );
        count.assert_async().await;
    }

    /// M1: a delete-by-query (and the refresh and count around it) runs on
    /// the maintenance budget, not the per-request timeout that bounds
    /// single-document writes and kNN.
    #[tokio::test]
    async fn maintenance_requests_outlive_the_per_request_timeout() {
        let server = MockServer::start_async().await;
        let mut c = cfg(&server.base_url());
        c.timeout_ms = Some(100);
        let index = ElasticRecall::new(&c).unwrap();
        server
            .mock_async(|when, then| {
                when.method(POST).path("/lambo-v-*/_delete_by_query");
                then.status(200)
                    .delay(Duration::from_millis(400))
                    .json_body(json!({ "deleted": 1, "version_conflicts": 0, "failures": [] }));
            })
            .await;
        server
            .mock_async(|when, then| {
                when.method(GET).path(format!(
                    "/lambo-meta/_doc/{}",
                    marker_id(&SessionId::new("s"))
                ));
                then.status(404)
                    .delay(Duration::from_millis(400))
                    .json_body(json!({ "found": false }));
            })
            .await;
        let sid = SessionId::new("s");
        let report = index.delete_session_docs(&sid, None).await.unwrap();
        assert_eq!(report.deleted, 1);
        assert!(
            index.read_marker(&sid).await.is_err(),
            "an ordinary request still times out"
        );
    }

    #[tokio::test]
    async fn an_index_is_created_once_with_its_contract_mapping() {
        let server = MockServer::start_async().await;
        let index = ElasticRecall::new(&cfg(&server.base_url())).unwrap();
        let name = index.index_name(&contract());
        let create = server
            .mock_async(|when, then| {
                when.method(PUT)
                    .path(format!("/{name}"))
                    .json_body_includes(
                        json!({ "mappings": { "properties": {
                        "embedding": { "type": "dense_vector", "dims": 2,
                                       "index": true, "similarity": "cosine",
                                       "index_options": { "type": "hnsw" } },
                        "session_id": { "type": "keyword" }
                    } } })
                        .to_string(),
                    );
                then.status(200).json_body(json!({ "acknowledged": true }));
            })
            .await;
        index.ensure_index(&contract()).await.unwrap();
        index.ensure_index(&contract()).await.unwrap();
        create.assert_calls_async(1).await;
    }

    #[tokio::test]
    async fn an_unreachable_cluster_is_an_error_not_a_hang() {
        // A port nothing listens on: connection refused, well inside the timeout.
        let index = ElasticRecall::new(&cfg("http://127.0.0.1:1")).unwrap();
        let err = index.read_marker(&SessionId::new("s")).await.unwrap_err();
        assert!(err.to_string().contains("recall index"), "{err}");
    }

    /// Pre-existing (found in #233 review): every response body, error
    /// bodies included, was read whole with `resp.bytes()`, bounded only by
    /// the request timeout. Past [`RESPONSE_BODY_CAP`] it is now refused,
    /// whether `Content-Length` announces it or it streams chunked, and the
    /// error quotes neither the body nor the key.
    ///
    /// Mutation: read with `resp.bytes()` again -> red (the padded body
    /// parses, and the marker read answers `Ok(None)`).
    #[tokio::test]
    async fn an_oversized_response_body_is_refused_unquoted() {
        const VAR: &str = "LAMBO_TEST_RECALL_BODY_CAP";
        let fake = format!("fake-{}-{}", "recall", "cap-key-xyzzy");
        // Valid JSON padded past the cap, ending in the key: a parse would
        // succeed and a quote would show it.
        let big = format!(
            "{{\"found\":false,\"pad\":\"{}{fake}\"}}",
            "x".repeat(RESPONSE_BODY_CAP)
        );

        let announced = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
            big.len()
        );
        let announced =
            crate::test_util::serve_raw_http_once(announced, vec![big.as_bytes().to_vec()]).await;

        let chunked =
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ntransfer-encoding: chunked\r\n\r\n"
                .to_string();
        let frames = big
            .as_bytes()
            .chunks(1024 * 1024)
            .map(|c| {
                let mut framed = format!("{:x}\r\n", c.len()).into_bytes();
                framed.extend_from_slice(c);
                framed.extend_from_slice(b"\r\n");
                framed
            })
            .chain(std::iter::once(b"0\r\n\r\n".to_vec()))
            .collect();
        let streamed = crate::test_util::serve_raw_http_once(chunked, frames).await;

        for base in [announced, streamed] {
            let index = {
                let env = crate::test_util::env_lock();
                env.set(VAR, &fake);
                ElasticRecall::new(&keyed(&base, VAR)).unwrap()
            };
            let text = index
                .read_marker(&SessionId::new("s"))
                .await
                .expect_err("an oversized body is an error")
                .to_string();
            assert!(
                text.contains(&format!("over {RESPONSE_BODY_CAP} bytes")),
                "{text}"
            );
            assert!(text.contains("body not shown"), "{text}");
            assert!(!text.contains("xyzzy") && !text.contains("xxxx"), "{text}");
        }
    }

    /// A delayed answer past the per-request timeout names the timeout with
    /// its cause, like a refused connection does its own kind: an operator
    /// tells a slow cluster from a dead one by the kind word.
    #[tokio::test]
    async fn a_delayed_response_names_the_timeout() {
        let server = MockServer::start_async().await;
        let mut c = cfg(&server.base_url());
        c.timeout_ms = Some(50);
        let index = ElasticRecall::new(&c).unwrap();
        server
            .mock_async(|when, then| {
                when.method(GET).path(format!(
                    "/lambo-meta/_doc/{}",
                    marker_id(&SessionId::new("s"))
                ));
                then.status(404)
                    .delay(Duration::from_millis(400))
                    .json_body(json!({ "found": false }));
            })
            .await;
        let text = index
            .read_marker(&SessionId::new("s"))
            .await
            .expect_err("a 400 ms delay past a 50 ms timeout must fail")
            .to_string();
        assert!(text.contains("recall index"), "{text}");
        assert!(text.contains("timed out"), "{text}");
        assert!(text.contains("caused by"), "{text}");
    }

    /// The kNN cap follows the request: never under the fixed cap, and wide
    /// enough for a large `k` at a wide contract.
    #[test]
    fn the_knn_body_cap_grows_with_k_and_dim() {
        assert_eq!(knn_body_cap(0, 1024), RESPONSE_BODY_CAP);
        assert_eq!(knn_body_cap(50, 1024), RESPONSE_BODY_CAP);
        assert_eq!(
            knn_body_cap(2048, 4096),
            2048 * (4096 * KNN_BYTES_PER_COMPONENT + KNN_BYTES_PER_HIT)
        );
        assert!(knn_body_cap(2048, 4096) > 100 * 1024 * 1024);
        assert_eq!(knn_body_cap(usize::MAX, 4096), usize::MAX);
    }

    /// A body the connection cuts off mid-read is the same transport error
    /// as a request that got no answer, and the partial body is not quoted.
    #[tokio::test]
    async fn a_response_body_cut_off_mid_read_is_a_transport_error() {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                    content-length: 100000\r\n\r\n"
            .to_string();
        let partial = br#"{"found":true,"_source":{"partial-marker-xyzzy":"#.to_vec();
        let base = crate::test_util::serve_raw_http_once(head, vec![partial]).await;
        let index = ElasticRecall::new(&cfg(&base)).unwrap();
        let err = index.read_marker(&SessionId::new("s")).await.unwrap_err();
        assert!(matches!(err, StoreError::Backend(_)), "{err:?}");
        let text = err.to_string();
        assert!(text.contains("recall index: read marker"), "{text}");
        assert!(
            !text.contains("xyzzy"),
            "the partial body is not quoted: {text}"
        );
    }
}
