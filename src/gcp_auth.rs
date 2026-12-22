//! Shared Google OAuth for every adapter that authenticates as a Google principal.
//!
//! Lambo talks to two Google services with **one identity**: the Gemini embedder calls
//! Vertex, and the Postgres store logs in to Cloud SQL with IAM database authentication.
//! Both read the same credential file ([`credentials_path`]: `GCP_LAMBO_CREDENTIALS`, then
//! `GOOGLE_APPLICATION_CREDENTIALS`, then the file `gcloud auth application-default login`
//! writes) and both exchange it for an OAuth access token. This module is that exchange,
//! once.
//!
//! It was two implementations until 2026-08-24: the embedder's in `embed/gemini.rs` and a
//! service-account-only copy here for the store. The copy was not merely duplication, it was
//! **wrong for the machine it ran on**: it parsed service-account keys only, so a host whose
//! credential is an authorized-user ADC file (which is what `gcloud auth
//! application-default login` writes, and what the live Vertex verification actually ran
//! with) could reach Vertex and could not reach Cloud SQL. One module, both grant types,
//! both consumers.
//!
//! **Grants.** A service-account key mints an RS256 JWT assertion
//! (`{iss, scope, aud, iat, exp}`) and exchanges it with the `jwt-bearer` grant. An
//! authorized-user ADC file uses the `refresh_token` grant. Either way the caller gets a
//! Bearer token cached until roughly a minute before `expires_in`.
//!
//! **Scopes are the caller's, on both grants.** Vertex wants `cloud-platform`; a Cloud SQL
//! IAM login wants `cloud-platform` plus `sqlservice.login`. The token source takes the
//! scope string rather than assuming one, and sends it on the wire either way: as the
//! signed `scope` claim in the JWT assertion, and as a `scope` form field on the
//! `refresh_token` grant (RFC 6749 section 6, where it is a **narrowing** request). So
//! neither consumer silently borrows the other's authority.
//!
//! The two grants differ in what a scope can reach, and the difference is the operator's
//! to know. A service-account key can ask for any scope the SA's IAM roles allow. An
//! authorized-user ADC can only ask for a subset of what it was granted at
//! `gcloud auth application-default login` time; asking for more is answered
//! `invalid_scope` by the token endpoint, which this module classifies
//! [`GoogleAuthError::Backend`]. That is the loud failure worth having: an ADC minted
//! without `sqlservice.login` fails at the token endpoint, naming the scope, instead of
//! being refused later by Postgres as opaque authentication noise. Mint one with
//! `gcloud auth application-default login --scopes=<cloud-platform>,<sqlservice.login>`
//! when the default set does not carry it.
//!
//! **Error classification is preserved across both consumers.** Transport failures are
//! [`GoogleAuthError::Unavailable`] (the caller may degrade); a non-2xx from the token
//! endpoint, or a private key that will not parse, is [`GoogleAuthError::Backend`]
//! (permanent, the operator fixes it). `embed/gemini.rs` maps these one-for-one onto
//! `EmbedError` so A3's degradation contract is unchanged.
//!
//! Gate: `embed-gemini` or `store-postgres`. Both enable the `reqwest` and `ring`
//! dependencies this module needs; neither is in the default feature set.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
#[cfg(test)]
use ring::signature::KeyPair;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Fallback OAuth token endpoint when the credential JSON omits `token_uri`.
pub const DEFAULT_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
/// Cloud-platform scope: what Vertex needs.
pub const SCOPE_CLOUD_PLATFORM: &str = "https://www.googleapis.com/auth/cloud-platform";
/// Additional scope a Cloud SQL IAM **database** login needs, on top of cloud-platform.
pub const SCOPE_SQL_LOGIN: &str = "https://www.googleapis.com/auth/sqlservice.login";
/// Scope string for the Cloud SQL IAM database login (both scopes, space separated).
pub const SCOPES_CLOUD_SQL_LOGIN: &str = "https://www.googleapis.com/auth/cloud-platform \
                                          https://www.googleapis.com/auth/sqlservice.login";
/// JWT lifetime: Google accepts up to 3600s.
pub(crate) const JWT_LIFETIME_SECS: u64 = 3600;
/// Cache an access token until this margin before `expires_in`.
const TOKEN_CACHE_MARGIN: Duration = Duration::from_secs(60);
const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// TTL assumed when the token response omits `expires_in`.
const DEFAULT_TOKEN_TTL_SECS: u64 = 3600;

/// Why a Google credential could not be turned into a Bearer token.
///
/// The split is the same one every lambo adapter draws: `Unavailable` is a condition that
/// may pass (the network, a file that is not there yet), `Backend` is a condition an
/// operator has to fix (a bad key, a rejected grant).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoogleAuthError {
    /// Transport failure, or a credential file that cannot be read or parsed.
    Unavailable(String),
    /// Permanent: the token endpoint refused, or the key material is unusable.
    Backend(String),
}

impl std::fmt::Display for GoogleAuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GoogleAuthError::Unavailable(m) | GoogleAuthError::Backend(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for GoogleAuthError {}

/// Parsed Google credentials: a service-account key or an authorized-user ADC file.
#[derive(Debug, Clone)]
pub enum GoogleCredentials {
    ServiceAccount {
        client_email: String,
        private_key: String,
        project_id: Option<String>,
        token_uri: String,
    },
    AuthorizedUser {
        client_id: String,
        client_secret: String,
        refresh_token: String,
        quota_project_id: Option<String>,
        token_uri: String,
    },
}

impl GoogleCredentials {
    /// The GCP project this credential implies, when it names one: a service-account key
    /// carries `project_id`, an ADC file carries `quota_project_id`. `None` means the
    /// caller must be told the project by config.
    pub fn project_id(&self) -> Option<String> {
        match self {
            GoogleCredentials::ServiceAccount { project_id, .. } => project_id.clone(),
            GoogleCredentials::AuthorizedUser {
                quota_project_id, ..
            } => quota_project_id.clone(),
        }
    }

    /// OAuth token endpoint this credential names (or the Google default).
    pub fn token_uri(&self) -> &str {
        match self {
            GoogleCredentials::ServiceAccount { token_uri, .. } => token_uri,
            GoogleCredentials::AuthorizedUser { token_uri, .. } => token_uri,
        }
    }
}

/// Raw service-account key JSON.
#[derive(Deserialize)]
struct ServiceAccountJson {
    client_email: String,
    private_key: String,
    project_id: Option<String>,
    #[serde(default)]
    token_uri: Option<String>,
}

/// Raw authorized-user ADC JSON.
#[derive(Deserialize)]
struct AuthorizedUserJson {
    client_id: String,
    client_secret: String,
    refresh_token: String,
    quota_project_id: Option<String>,
    #[serde(default)]
    token_uri: Option<String>,
}

/// The credential file this process should use, if it has one.
///
/// In order, the first that answers wins:
///
/// 1. `GCP_LAMBO_CREDENTIALS`, so a deployment can point lambo at one identity without
///    disturbing whatever `GOOGLE_APPLICATION_CREDENTIALS` means to the rest of the machine;
/// 2. `GOOGLE_APPLICATION_CREDENTIALS`;
/// 3. the file `gcloud auth application-default login` writes (issue #7), at
///    [`gcloud_adc_path`]: `$CLOUDSDK_CONFIG/application_default_credentials.json` when
///    `CLOUDSDK_CONFIG` is set, else `~/.config/gcloud/application_default_credentials.json`
///    (`%APPDATA%\gcloud\application_default_credentials.json` on Windows).
///
/// The two variables are returned as given, without looking at the file, so a variable
/// naming a missing file still fails loudly in [`load_credentials`], naming the path,
/// instead of falling through to some other identity. The gcloud file is only an answer if
/// it exists and is a file (a symlink to one counts): it is a default the operator may never
/// have created, and its absence means "no credential", not "a broken one".
///
/// **An empty value is an absent value**, the same rule `Config::overlay_env` applies
/// everywhere else: `GCP_LAMBO_CREDENTIALS=` in a shell profile must not shadow a working
/// `GOOGLE_APPLICATION_CREDENTIALS` and leave the caller refusing with a nameless path, and
/// `CLOUDSDK_CONFIG=` means gcloud's default directory, as it does to gcloud.
pub fn credentials_path() -> Option<PathBuf> {
    credentials_path_with(|var| std::env::var_os(var), cfg!(windows), Path::is_file)
}

/// The gcloud application-default credentials file this process would consult, whether or
/// not it exists: `$CLOUDSDK_CONFIG/application_default_credentials.json` when
/// `CLOUDSDK_CONFIG` is set, else gcloud's default configuration directory under `$HOME`
/// (`%APPDATA%` on Windows). `None` when neither is set, or the home directory is not an
/// absolute path, which leaves nothing to look in.
pub fn gcloud_adc_path() -> Option<PathBuf> {
    gcloud_adc_path_with(|var| std::env::var_os(var), cfg!(windows))
}

/// [`gcloud_adc_path`] for an error message: the path lambo looked for, or why it had
/// none to look for.
pub fn describe_gcloud_adc_path() -> String {
    match gcloud_adc_path() {
        Some(p) => format!("looked for {}", p.display()),
        None if cfg!(windows) => "no CLOUDSDK_CONFIG or APPDATA to find it by".to_owned(),
        None => "no CLOUDSDK_CONFIG or absolute HOME to find it by".to_owned(),
    }
}

/// [`credentials_path`] with the environment, the platform and the existence check
/// injected, so the precedence can be tested without the real `HOME` or a real gcloud.
fn credentials_path_with(
    lookup: impl Fn(&str) -> Option<OsString>,
    windows: bool,
    is_file: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let var = |name: &str| lookup(name).filter(|v| !v.is_empty());
    var(GCP_CREDENTIALS_ENV)
        .or_else(|| var(ADC_CREDENTIALS_ENV))
        .map(PathBuf::from)
        .or_else(|| gcloud_adc_path_with(&lookup, windows).filter(|p| is_file(p)))
}

/// [`gcloud_adc_path`] with the environment and the platform injected.
fn gcloud_adc_path_with(
    lookup: impl Fn(&str) -> Option<OsString>,
    windows: bool,
) -> Option<PathBuf> {
    let var = |name: &str| lookup(name).filter(|v| !v.is_empty());
    let dir = match var(CLOUDSDK_CONFIG_ENV) {
        // gcloud takes this directory as given, relative or not.
        Some(dir) => PathBuf::from(dir),
        None => {
            let (home_var, below): (&str, &[&str]) = if windows {
                ("APPDATA", &["gcloud"])
            } else {
                ("HOME", &[".config", "gcloud"])
            };
            // A relative home would resolve against whatever directory lambo was started
            // in, which is not where gcloud wrote anything.
            let home = PathBuf::from(var(home_var)?);
            if !home.is_absolute() {
                return None;
            }
            below.iter().fold(home, |p, part| p.join(part))
        }
    };
    Some(dir.join(ADC_FILE_NAME))
}

/// Lambo's own credential variable: first in [`credentials_path`]'s chain.
pub const GCP_CREDENTIALS_ENV: &str = "GCP_LAMBO_CREDENTIALS";
/// Google's conventional credential variable: second in [`credentials_path`]'s chain.
pub const ADC_CREDENTIALS_ENV: &str = "GOOGLE_APPLICATION_CREDENTIALS";
/// gcloud's configuration-directory override, which moves the file `gcloud auth
/// application-default login` writes: third in [`credentials_path`]'s chain.
pub const CLOUDSDK_CONFIG_ENV: &str = "CLOUDSDK_CONFIG";
/// The file `gcloud auth application-default login` writes in its configuration directory.
const ADC_FILE_NAME: &str = "application_default_credentials.json";

/// Read and parse a Google credentials file (service-account key or authorized-user ADC).
pub fn load_credentials(path: &Path) -> Result<GoogleCredentials, GoogleAuthError> {
    let raw = std::fs::read_to_string(path).map_err(|e| {
        GoogleAuthError::Unavailable(format!(
            "cannot read Google credentials {}: {e}",
            path.display()
        ))
    })?;
    let v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| {
        GoogleAuthError::Unavailable(format!(
            "malformed Google credentials {}: {e}",
            path.display()
        ))
    })?;
    let cred_type = v
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("service_account");
    match cred_type {
        "service_account" => {
            let sa: ServiceAccountJson = serde_json::from_value(v).map_err(|e| {
                GoogleAuthError::Unavailable(format!(
                    "malformed service-account credentials {}: {e}",
                    path.display()
                ))
            })?;
            if sa.client_email.is_empty() || sa.private_key.is_empty() {
                return Err(GoogleAuthError::Unavailable(
                    "service-account credentials missing client_email or private_key".into(),
                ));
            }
            Ok(GoogleCredentials::ServiceAccount {
                client_email: sa.client_email,
                private_key: sa.private_key,
                project_id: sa.project_id,
                token_uri: sa
                    .token_uri
                    .unwrap_or_else(|| DEFAULT_TOKEN_URI.to_string()),
            })
        }
        "authorized_user" => {
            let au: AuthorizedUserJson = serde_json::from_value(v).map_err(|e| {
                GoogleAuthError::Unavailable(format!(
                    "malformed authorized-user credentials {}: {e}",
                    path.display()
                ))
            })?;
            if au.client_id.is_empty() || au.client_secret.is_empty() || au.refresh_token.is_empty()
            {
                return Err(GoogleAuthError::Unavailable(
                    "authorized-user credentials missing client_id, client_secret or refresh_token"
                        .into(),
                ));
            }
            Ok(GoogleCredentials::AuthorizedUser {
                client_id: au.client_id,
                client_secret: au.client_secret,
                refresh_token: au.refresh_token,
                quota_project_id: au.quota_project_id,
                token_uri: au
                    .token_uri
                    .unwrap_or_else(|| DEFAULT_TOKEN_URI.to_string()),
            })
        }
        other => Err(GoogleAuthError::Unavailable(format!(
            "unsupported Google credentials type {other:?} in {}",
            path.display()
        ))),
    }
}

fn rsa_signing_key(private_key: &str) -> Result<ring::rsa::KeyPair, GoogleAuthError> {
    let invalid =
        || GoogleAuthError::Backend("failed to parse service-account private key PEM".into());
    let key = pem::parse(private_key).map_err(|_| invalid())?;
    match key.tag() {
        "PRIVATE KEY" => ring::rsa::KeyPair::from_pkcs8(key.contents()),
        // Retain support for PKCS#1 keys accepted by the previous signer.
        "RSA PRIVATE KEY" => ring::rsa::KeyPair::from_der(key.contents()),
        _ => return Err(invalid()),
    }
    .map_err(|_| invalid())
}

/// JWT claims carried by the service-account assertion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Claims {
    pub(crate) iss: String,
    pub(crate) scope: String,
    pub(crate) aud: String,
    pub(crate) iat: u64,
    pub(crate) exp: u64,
}

/// Build a `reqwest::Client` with the timeouts every Google call here uses.
pub fn build_client() -> Result<reqwest::Client, GoogleAuthError> {
    crate::http_client::builder()
        .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
        .timeout(DEFAULT_REQUEST_TIMEOUT)
        .build()
        .map_err(|e| GoogleAuthError::Unavailable(format!("failed to build HTTP client: {e}")))
}

/// Mints and caches an OAuth access token for a Google principal.
///
/// One instance per consumer: the embedder holds one scoped to Vertex, the Postgres store
/// holds one scoped to a Cloud SQL IAM login. Sharing the credential file is the point;
/// sharing a token across scopes is not.
#[derive(Debug)]
pub struct GoogleOAuthTokenSource {
    creds: GoogleCredentials,
    client: reqwest::Client,
    scope: String,
    /// The live token and the instant it stops being handed out.
    cached: Option<(String, Instant)>,
}

impl GoogleOAuthTokenSource {
    /// A token source for **Vertex**: the cloud-platform scope and nothing wider.
    ///
    /// Callers name the consumer rather than the scope so a scope cannot be got wrong at a
    /// call site: getting it wrong now means editing this function, which
    /// `vertex_asks_for_cloud_platform_only` pins.
    pub fn for_vertex(
        creds: GoogleCredentials,
        client: reqwest::Client,
    ) -> Result<Self, GoogleAuthError> {
        Self::new(creds, client, SCOPE_CLOUD_PLATFORM)
    }

    /// A token source for a **Cloud SQL IAM database login**: cloud-platform plus
    /// `sqlservice.login`, which is the scope the login itself requires. See
    /// [`Self::for_vertex`] for why this is a named constructor.
    pub fn for_cloud_sql(
        creds: GoogleCredentials,
        client: reqwest::Client,
    ) -> Result<Self, GoogleAuthError> {
        Self::new(creds, client, SCOPES_CLOUD_SQL_LOGIN)
    }

    /// The scope this source asks for. Since the refresh grant sends it as a **narrowing**
    /// request, a source that asks for more than its credential was granted fails at the
    /// token endpoint with `invalid_scope`, which is why the value is worth asserting.
    pub fn scope(&self) -> &str {
        &self.scope
    }

    /// Build a token source for an explicit `scope` (see [`SCOPE_CLOUD_PLATFORM`],
    /// [`SCOPES_CLOUD_SQL_LOGIN`]). Prefer [`Self::for_vertex`] or [`Self::for_cloud_sql`];
    /// this stays for tests and for a consumer neither of those describes. No network is
    /// touched until the first token is asked for.
    pub fn new(
        creds: GoogleCredentials,
        client: reqwest::Client,
        scope: impl Into<String>,
    ) -> Result<Self, GoogleAuthError> {
        Ok(Self {
            creds,
            client,
            scope: scope.into(),
            cached: None,
        })
    }

    /// Mint the RS256 JWT assertion (service-account only; exposed for tests). A private
    /// key that will not parse or sign is a permanent, operator-fixing `Backend`.
    pub fn mint_jwt(&self) -> Result<String, GoogleAuthError> {
        let GoogleCredentials::ServiceAccount {
            client_email,
            private_key,
            ..
        } = &self.creds
        else {
            return Err(GoogleAuthError::Unavailable(
                "JWT minting requires service-account credentials".into(),
            ));
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| GoogleAuthError::Unavailable(format!("system clock before epoch: {e}")))?
            .as_secs();
        let claims = Claims {
            iss: client_email.clone(),
            scope: self.scope.clone(),
            aud: self.creds.token_uri().to_string(),
            iat: now,
            exp: now + JWT_LIFETIME_SECS,
        };
        // Keep the assertion's JOSE header and claim order on the wire.
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"RS256"}"#);
        let claims = serde_json::to_vec(&claims).map_err(|_| {
            GoogleAuthError::Backend("failed to serialize service-account JWT claims".into())
        })?;
        let payload = URL_SAFE_NO_PAD.encode(claims);
        let message = format!("{header}.{payload}");
        let key = rsa_signing_key(private_key)?;
        let mut signature = vec![0; key.public().modulus_len()];
        key.sign(
            &ring::signature::RSA_PKCS1_SHA256,
            &ring::rand::SystemRandom::new(),
            message.as_bytes(),
            &mut signature,
        )
        .map_err(|_| GoogleAuthError::Backend("failed to sign service-account JWT".into()))?;
        Ok(format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }

    /// A valid Bearer token, minted or from cache.
    pub async fn access_token(&mut self) -> Result<String, GoogleAuthError> {
        Ok(self.access_token_with_expiry().await?.0)
    }

    /// [`Self::access_token`], plus the instant this token stops being handed out.
    ///
    /// The expiry is what lets a caller that cannot re-authenticate an existing connection
    /// rebuild it in time: the Postgres store passes the token as a connection password,
    /// so it rebuilds its pool at this instant rather than discovering expiry as a login
    /// failure an hour into a session.
    pub async fn access_token_with_expiry(&mut self) -> Result<(String, Instant), GoogleAuthError> {
        if let Some((token, expires_at)) = &self.cached
            && Instant::now() < *expires_at
        {
            return Ok((token.clone(), *expires_at));
        }
        let params: Vec<(&'static str, String)> = match &self.creds {
            GoogleCredentials::ServiceAccount { .. } => {
                let jwt = self.mint_jwt()?;
                vec![
                    (
                        "grant_type",
                        "urn:ietf:params:oauth:grant-type:jwt-bearer".to_string(),
                    ),
                    ("assertion", jwt),
                ]
            }
            GoogleCredentials::AuthorizedUser {
                client_id,
                client_secret,
                refresh_token,
                ..
            } => vec![
                ("grant_type", "refresh_token".to_string()),
                ("client_id", client_id.clone()),
                ("client_secret", client_secret.clone()),
                ("refresh_token", refresh_token.clone()),
                // RFC 6749 section 6: `scope` on a refresh grant is a **narrowing**
                // request, and must be a subset of what the refresh token was granted.
                // Sending it is what makes the caller's scope real on this grant rather
                // than merely documented: ask for more than was granted and Google
                // answers `invalid_scope` at the token endpoint, which this module
                // classifies `Backend` and the operator sees immediately. Omit it and an
                // ADC minted without `sqlservice.login` would sail past here and be
                // refused later, at the database, as opaque authentication noise.
                ("scope", self.scope.clone()),
            ],
        };
        let resp = self
            .client
            .post(self.creds.token_uri())
            .form(&params)
            .send()
            .await
            .map_err(|e| {
                GoogleAuthError::Unavailable(format!("OAuth token endpoint unreachable: {e}"))
            })?;
        let status = resp.status();
        let body: serde_json::Value = resp.json().await.map_err(|e| {
            GoogleAuthError::Backend(format!(
                "OAuth token endpoint returned unparseable JSON: {e}"
            ))
        })?;
        if !status.is_success() {
            return Err(GoogleAuthError::Backend(format!(
                "OAuth token endpoint returned {status}: {body}"
            )));
        }
        let token = body
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                GoogleAuthError::Backend("OAuth token response missing access_token".into())
            })?
            .to_string();
        // TTL default when `expires_in` is absent; never cache for longer than it.
        let expires_in = body
            .get("expires_in")
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_TOKEN_TTL_SECS);
        let ttl = expires_in
            .saturating_sub(TOKEN_CACHE_MARGIN.as_secs())
            .max(1);
        let expires_at = Instant::now() + Duration::from_secs(ttl);
        self.cached = Some((token.clone(), expires_at));
        Ok((token, expires_at))
    }
}

/// RSA test key pair. Test-only, and never a credential: it exists so JWT minting and the
/// credential-file paths are provable without a real service account. Shared by the
/// embedder's and the store's tests through `pub(crate)`.
#[cfg(test)]
pub(crate) const TEST_RSA_PRIVATE_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQDgTiqLX+Re051H
YBfWTwHojXANv7kFLmXZZtY6c+p5qO+TfIOWaocCH08zqzkMuEFf4wJ+HU2Zz7rt
EyNrsWuqIVGi8rDqQ9h//0w1pcbBrxH5qZzA4VGKMtwUowVsI7K31xsYq+4V0btq
BUn41iuC9DyTuguC9V/6a2GwfmqRGT80bOd+6HIINGFXpgm5n7D2jaHqx2MhLnle
WnZGIerDK2dmRQkMJY/HxhnzM+n2Q9FXEhPk0qJHb2Hzd0OCgMOZBE5x2zw0+HWI
WbAj3BK+N6IIJQQ31uNZF8PxyoLGw8v5+dez+9E1+63MVv3jEqvDyXLcttg6JH5P
sETfhndbAgMBAAECggEADpv4uGgv+x8kTMxM8SfnM2rW5AZbOiOp/Y1toZQALxla
NUx0U50vmutIINDjn9j2ZRTniihFcCGwBpXrBi4hmYyfARJ2hGOT285Ye9wGxIGv
FYg/De7+/RXP8MYnacIvdzra6HH2SVSGNOMQTNVCMz7OHT8OVeK+dBR/Ydvx++4+
Q4pkdzIbWNSTVlnGCEnWIJcYoW2Xlu55vy0VqBriZJjYJ7SHCFf5916mEHzhUk1d
NODePUX5IK5JW2W+4CaTDGV5djUZXr8CXZW5vVS2HkiYh0Xho3Lti1XajpHR7w0W
tZwFyOJBVhtSuOtt43O1SEnQpQ64r0+gi481SzsAxQKBgQD9+UfOiPlyBNqp8fmL
8DBSiWjJ/mFlPJptj5k2RGT5qD7fjnwZ/OrD+xfjWlA04U1FVsjYT4ldncHPkViu
qr/1taorMQpurAkBp23H9MUF4S8ieROA4ybke7GjcnimiysgzTIjVYbT1Hk7+2Td
KUDJHYUtNYjKPCEp/Hp77AkETQKBgQDiGEpfAVq2EZGpjCuseRt//H+4nYyGLtKO
/f6kyDhmHbLR/4HCmKj66yP6A9taNcICSSZ4en62EJlUB26pHsuteUlLIAk75ZKi
xdZyXHam963MbHf7+qmEzS6Y5nPs6dH1WeWT/Q5zW8W+9V7+GQ2bClubJ2mvOyNV
ksSAoDpeRwKBgQCMiWmTvzYRQuBhFBYbupByy7ihtdLdO1jU8ZY9ckFR6SjJekXv
94VNZ1+DnlEtwdKJYQmIsRJ5LDe4DVy+YpwQcjM07VExhp8BPE3CTQ7NPxte/xKs
yoWV/2B/6nMa7X2zC/kHlmciRrvDVkwtGYvQ/jXYm3wTNIzBeAWrFySyLQKBgBC2
EukqxHWonseVYLUCzpGLLDWND5HrbAy9oVC0q9aAY3M6G3Eyr2q8bpBQMKpeRtS8
a2eERlFWsL6RPhCqAgv0ZwJyf7w5n7kAPnV9eBenPuVZLxUk1drG/6a1geQE9Eva
NSnXDnZgViFjKX5Gg8bt4Q96vkkBaf8tNfD75tSJAoGBAPnbWbn/2JGSoDBBpbxF
QIunSRniqPIDbWbI2npY3DS7/2MnpyADY6GByjvZ19Lk1yhtO0/WEMNMKl+rsaNO
QDEwl2KdTKA4jCDdjj6tLKZ88NpSvYY/iJQVT8RM0ciJ76wbtYudZTBfEt7OosA6
mDN1kibH7c0cAYkeC2hN6nAG
-----END PRIVATE KEY-----";

#[cfg(test)]
pub(crate) fn verify_test_assertion(jwt: &str) -> Option<Claims> {
    let (message, signature) = jwt.rsplit_once('.')?;
    let (header, claims) = message.split_once('.')?;
    if header != "eyJ0eXAiOiJKV1QiLCJhbGciOiJSUzI1NiJ9" {
        return None;
    }
    let key = rsa_signing_key(TEST_RSA_PRIVATE_KEY_PEM).expect("fixture RSA key");
    let public = ring::signature::UnparsedPublicKey::new(
        &ring::signature::RSA_PKCS1_2048_8192_SHA256,
        key.public_key().as_ref(),
    );
    public
        .verify(message.as_bytes(), &URL_SAFE_NO_PAD.decode(signature).ok()?)
        .ok()?;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    pub(crate) fn sample_credentials(token_uri: &str) -> GoogleCredentials {
        GoogleCredentials::ServiceAccount {
            client_email: "sa@example.com".to_string(),
            private_key: TEST_RSA_PRIVATE_KEY_PEM.to_string(),
            project_id: Some("proj".to_string()),
            token_uri: token_uri.to_string(),
        }
    }

    pub(crate) fn sample_authorized_user(token_uri: &str) -> GoogleCredentials {
        GoogleCredentials::AuthorizedUser {
            client_id: "client-1".to_string(),
            client_secret: "secret-1".to_string(),
            refresh_token: "refresh-1".to_string(),
            quota_project_id: Some("quota-proj".to_string()),
            token_uri: token_uri.to_string(),
        }
    }

    #[test]
    fn mints_and_verifies_service_account_jwt() {
        let src = GoogleOAuthTokenSource::new(
            sample_credentials(DEFAULT_TOKEN_URI),
            crate::http_client::test_client(),
            SCOPE_CLOUD_PLATFORM,
        )
        .unwrap();
        let jwt = src.mint_jwt().unwrap();
        let (header, _) = jwt.split_once('.').unwrap();
        assert_eq!(header, "eyJ0eXAiOiJKV1QiLCJhbGciOiJSUzI1NiJ9");
        let claims = verify_test_assertion(&jwt).expect("valid signed assertion");
        assert_eq!(claims.iss, "sa@example.com");
        assert_eq!(claims.scope, SCOPE_CLOUD_PLATFORM);
        assert_eq!(claims.aud, DEFAULT_TOKEN_URI);
        assert_eq!(claims.exp - claims.iat, JWT_LIFETIME_SECS);
    }

    /// The scope is the caller's, and it reaches the wire: a Cloud SQL login must not be
    /// signed with Vertex's scope set just because the embedder was written first.
    #[test]
    fn the_callers_scope_is_the_one_signed() {
        let src = GoogleOAuthTokenSource::new(
            sample_credentials(DEFAULT_TOKEN_URI),
            crate::http_client::test_client(),
            SCOPES_CLOUD_SQL_LOGIN,
        )
        .unwrap();
        let jwt = src.mint_jwt().unwrap();
        let claims = verify_test_assertion(&jwt).expect("valid signed assertion");
        assert_eq!(claims.scope, SCOPES_CLOUD_SQL_LOGIN);
    }

    /// L1-R2-1. The scope each consumer asks for is a property of the named constructor,
    /// not of a string typed at a call site. Both call sites go through these, so swapping
    /// the two scopes is a one-line change these two tests catch.
    #[test]
    fn vertex_asks_for_cloud_platform_only() {
        let src = GoogleOAuthTokenSource::for_vertex(
            sample_credentials(DEFAULT_TOKEN_URI),
            crate::http_client::test_client(),
        )
        .unwrap();
        assert_eq!(src.scope(), SCOPE_CLOUD_PLATFORM);
        assert!(
            !src.scope().contains("sqlservice.login"),
            "Vertex must not carry the database login scope: {:?}",
            src.scope()
        );
    }

    #[test]
    fn a_cloud_sql_login_asks_for_the_database_login_scope() {
        let src = GoogleOAuthTokenSource::for_cloud_sql(
            sample_credentials(DEFAULT_TOKEN_URI),
            crate::http_client::test_client(),
        )
        .unwrap();
        assert!(
            src.scope().contains(SCOPE_SQL_LOGIN),
            "a Cloud SQL IAM login without sqlservice.login is refused by the database: {:?}",
            src.scope()
        );
        assert!(
            src.scope().contains(SCOPE_CLOUD_PLATFORM),
            "{:?}",
            src.scope()
        );
    }

    const BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
    const END: &str = "-----END PRIVATE KEY-----";

    /// The fixture key's base64 lines, without the two marker lines.
    fn body() -> String {
        let inner = TEST_RSA_PRIVATE_KEY_PEM
            .strip_prefix(BEGIN)
            .and_then(|rest| rest.strip_suffix(END))
            .expect("fixture markers");
        inner.trim().to_string()
    }

    /// `body` between the marker lines of `tag`.
    fn armored(tag: &str, body: &str) -> String {
        format!("-----BEGIN {tag}-----\n{body}\n-----END {tag}-----\n")
    }

    /// The fixture key in the PKCS#1 form (`RSA PRIVATE KEY`): its PKCS#8
    /// DER without the 26-byte wrapper a 2048-bit RSA key has.
    fn pkcs1_body() -> String {
        use base64::engine::general_purpose::STANDARD;
        let der = STANDARD
            .decode(body().replace('\n', ""))
            .expect("fixture base64");
        STANDARD.encode(&der[26..])
    }

    /// Whether the signer takes `pem`. A key it takes must be the fixture
    /// key, so a spelling can never select some other block's key unseen.
    fn signer_accepts(pem: &str) -> bool {
        let fixture = rsa_signing_key(TEST_RSA_PRIVATE_KEY_PEM).expect("fixture RSA key");
        match rsa_signing_key(pem) {
            Ok(key) => {
                assert_eq!(
                    key.public_key().as_ref(),
                    fixture.public_key().as_ref(),
                    "{pem:?}"
                );
                true
            }
            Err(err) => {
                assert_eq!(
                    err.to_string(),
                    GoogleAuthError::Backend(
                        "failed to parse service-account private key PEM".into()
                    )
                    .to_string(),
                    "{pem:?}"
                );
                false
            }
        }
    }

    /// Which spellings of a service-account `private_key` the signer takes,
    /// pinned so a PEM parser upgrade cannot widen or narrow the set
    /// unnoticed (written for pem 3 to 4; every case reads the same on both).
    #[test]
    fn the_signer_takes_one_key_block_and_refuses_the_rest() {
        let body = body();
        let pkcs8 = armored("PRIVATE KEY", &body);
        let certificate = armored("CERTIFICATE", "AQID");
        let accepted = [
            TEST_RSA_PRIVATE_KEY_PEM.to_string(),
            pkcs8.clone(),
            // Line ends: CRLF, a lone CR, none at all, and indented lines.
            pkcs8.replace('\n', "\r\n"),
            pkcs8.replace('\n', "\r"),
            pkcs8.replace('\n', ""),
            pkcs8.replace('\n', "\n  \t"),
            // The PKCS#1 form, under its own tag.
            armored("RSA PRIVATE KEY", &pkcs1_body()),
            // Text around the block, as `openssl pkcs12` writes it.
            format!("Bag Attributes\n    friendlyName: sa\n{pkcs8}trailing text\n"),
            // The first block is the key; a later block is not read.
            format!("{pkcs8}{certificate}"),
            format!("{pkcs8}{}", armored("PRIVATE KEY", "not base64 *")),
            // Header lines, which a blank line ends, and blank lines before
            // the body.
            armored("PRIVATE KEY", &format!("Name: value\n\n{body}")),
            armored("PRIVATE KEY", &format!("Name: value\r\n\r\n{body}")),
            armored("PRIVATE KEY", &format!("\r\n\r\n{body}")),
        ];
        for pem in &accepted {
            assert!(signer_accepts(pem), "{pem:?}");
        }

        let mut bad_symbol = body.clone();
        bad_symbol.replace_range(100..101, "*");
        let mut early_padding = body.clone();
        early_padding.replace_range(100..101, "=");
        let short = body.lines().skip(1).collect::<Vec<_>>().join("\n");
        let refused = [
            String::new(),
            " \n".to_string(),
            // No armor, half of it, or markers that do not agree.
            body.clone(),
            format!("{BEGIN}\n{body}\n"),
            format!("{body}\n{END}\n"),
            format!("{BEGIN}\n{body}\n-----END RSA PRIVATE KEY-----\n"),
            format!("----BEGIN PRIVATE KEY-----\n{body}\n{END}\n"),
            format!("{BEGIN}\n{body}\n----END PRIVATE KEY-----\n"),
            format!("{BEGIN}\n{body}\n------END PRIVATE KEY-----\n"),
            pkcs8.to_lowercase(),
            // A tag that is not an unencrypted RSA key's, or the other form's.
            armored("CERTIFICATE", &body),
            armored("PUBLIC KEY", &body),
            armored("EC PRIVATE KEY", &body),
            armored("ENCRYPTED PRIVATE KEY", &body),
            armored("RSA PRIVATE KEY", &body),
            armored("PRIVATE KEY", &pkcs1_body()),
            // A body that is not this key's base64.
            armored("PRIVATE KEY", ""),
            armored("PRIVATE KEY", &bad_symbol),
            armored("PRIVATE KEY", &early_padding),
            armored("PRIVATE KEY", &short),
            armored("PRIVATE KEY", &body.replace('+', "-").replace('/', "_")),
            // A blank line inside or after the body makes what is before it
            // header lines, which it is not.
            armored("PRIVATE KEY", &body.replacen('\n', "\n\n", 1)),
            armored("PRIVATE KEY", &body.replacen('\n', "\r\n\r\n", 1)),
            armored("PRIVATE KEY", &format!("{body}\n")),
            // Spelled out, since `armored` ends the body with a `\n` of its own,
            // which would make a plain blank line of the CRLF one.
            format!("{BEGIN}\n{body}\r\n\r\n{END}\n"),
            // The first block decides: a key after another block is not used.
            format!("{certificate}{pkcs8}"),
            format!("{}{pkcs8}", armored("PRIVATE KEY", "AQID")),
        ];
        for pem in &refused {
            assert!(!signer_accepts(pem), "{pem:?}");
        }
    }

    /// What pem 4.0.1 changed for the signer. pem 3 could miss a marker when
    /// the text just before it looked like the marker's own start: a stray
    /// dash or a cut-off marker before `-----BEGIN ` or `-----END `, or a
    /// stray CR before the blank CRLF line that ends a block's header lines.
    /// pem 4.0.1 finds the first of each, whatever comes before it.
    #[test]
    fn a_marker_after_part_of_itself_is_found() {
        let body = body();
        let pkcs8 = armored("PRIVATE KEY", &body);
        // A BEGIN line that pem 3 missed. Refused by pem 3, accepted now.
        assert!(signer_accepts(&format!("-{pkcs8}")));
        assert!(signer_accepts(&format!("note ---------{pkcs8}")));
        assert!(signer_accepts(&format!("-----B{pkcs8}")));
        // Accepted by pem 3, which read the second block; refused now, as
        // the same text is without the dash.
        for first in [
            armored("CERTIFICATE", "AQID"),
            armored("PRIVATE KEY", "AQID"),
        ] {
            assert!(!signer_accepts(&format!("-{first}{pkcs8}")));
            assert!(!signer_accepts(&format!("{first}{pkcs8}")));
        }

        // A blank CRLF line after a stray CR. In or after the body, accepted
        // by pem 3 and refused now, as a plain blank line there always was.
        // The second is spelled out, since `armored` ends the body with a
        // `\n` of its own, and pem 3 refused the plain blank line that makes.
        for pem in [
            armored("PRIVATE KEY", &body.replacen('\n', "\r\r\n\r\n", 1)),
            format!("{BEGIN}\n{body}\r\r\n\r\n{END}\n"),
        ] {
            assert!(!signer_accepts(&pem), "{pem:?}");
        }
        // After header lines, refused by pem 3 and accepted now.
        let headed = format!("Name: value\r\r\n\r\n{body}");
        assert!(signer_accepts(&armored("PRIVATE KEY", &headed)));

        // An END marker after a dash in a header line. Accepted by pem 3,
        // which read on to the next one; refused now, as the same text is
        // without the dash.
        for dash in ["-", ""] {
            let headed = format!("Name: {dash}{END}\n\n{body}");
            assert!(!signer_accepts(&armored("PRIVATE KEY", &headed)));
        }
    }

    /// An injected environment: `(name, value)` pairs, everything else unset.
    fn env_of<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| OsString::from(v))
        }
    }

    /// The chain with every gcloud candidate "existing", so the answer is the first
    /// candidate the chain reaches.
    fn first_candidate(pairs: &[(&str, &str)], windows: bool) -> Option<PathBuf> {
        credentials_path_with(env_of(pairs), windows, |_| true)
    }

    /// L1-R2-2 and L1-R2-3. Precedence is only meaningful when both variables are set, and
    /// an empty value is an absent value: `GCP_LAMBO_CREDENTIALS=` left in a shell profile
    /// must not shadow a working `GOOGLE_APPLICATION_CREDENTIALS`. No gcloud file exists
    /// here, so the variables are the whole answer.
    #[test]
    fn the_shared_variable_wins_but_an_empty_one_does_not_shadow() {
        let none = |_: &Path| false;
        let path = |pairs: &[(&str, &str)]| credentials_path_with(env_of(pairs), false, none);
        let both = path(&[
            (GCP_CREDENTIALS_ENV, "/shared/creds.json"),
            (ADC_CREDENTIALS_ENV, "/adc/creds.json"),
            ("HOME", "/home/op"),
        ]);
        let shared_empty = path(&[
            (GCP_CREDENTIALS_ENV, ""),
            (ADC_CREDENTIALS_ENV, "/adc/creds.json"),
        ]);
        let shared_unset = path(&[(ADC_CREDENTIALS_ENV, "/adc/creds.json")]);
        let both_empty = path(&[
            (GCP_CREDENTIALS_ENV, ""),
            (ADC_CREDENTIALS_ENV, ""),
            ("HOME", "/home/op"),
        ]);

        assert_eq!(
            both.as_deref(),
            Some(Path::new("/shared/creds.json")),
            "the shared variable outranks the Google-standard one when both are set"
        );
        assert_eq!(
            shared_empty.as_deref(),
            Some(Path::new("/adc/creds.json")),
            "an empty shared variable must not shadow a working one"
        );
        assert_eq!(shared_unset.as_deref(), Some(Path::new("/adc/creds.json")));
        assert_eq!(
            both_empty, None,
            "two empty values and no gcloud file name no credential file"
        );
    }

    /// Issue #7: each link of the chain outranks the ones after it, and the gcloud file is
    /// `$CLOUDSDK_CONFIG/...` when that is set and the platform default otherwise.
    #[test]
    fn the_chain_is_shared_then_google_then_cloudsdk_config_then_the_gcloud_default() {
        let all = [
            (GCP_CREDENTIALS_ENV, "/shared/creds.json"),
            (ADC_CREDENTIALS_ENV, "/adc/creds.json"),
            (CLOUDSDK_CONFIG_ENV, "/opt/gcloud-cfg"),
            ("HOME", "/home/op"),
            ("APPDATA", "/appdata/op/Roaming"),
        ];
        for windows in [false, true] {
            let at = |skip: usize| first_candidate(&all[skip..], windows);
            assert_eq!(at(0), Some(PathBuf::from("/shared/creds.json")));
            assert_eq!(at(1), Some(PathBuf::from("/adc/creds.json")));
            assert_eq!(
                at(2),
                Some(Path::new("/opt/gcloud-cfg").join("application_default_credentials.json")),
                "CLOUDSDK_CONFIG outranks the home directory (windows: {windows})"
            );
        }
        assert_eq!(
            first_candidate(&all[3..], false),
            Some(PathBuf::from(
                "/home/op/.config/gcloud/application_default_credentials.json"
            )),
            "Unix default"
        );
        assert_eq!(
            first_candidate(&all[3..], true),
            Some(
                PathBuf::from("/appdata/op/Roaming")
                    .join("gcloud")
                    .join("application_default_credentials.json")
            ),
            "Windows default reads APPDATA, not HOME"
        );
        assert_eq!(
            first_candidate(&[("APPDATA", "/appdata")], false),
            None,
            "Unix never reads APPDATA"
        );
    }

    /// The gcloud file is a default the operator may never have created: it answers only
    /// when it exists as a file, and an absent one falls through to "no credential" rather
    /// than to a path that fails to load. The variables, by contrast, are never checked.
    #[test]
    fn the_gcloud_file_answers_only_when_it_is_a_file() {
        let dir = crate::test_util::ScratchDir::new("lambo-gcp-adc-chain");
        let cfg_dir = dir.join("gcloud");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        let cfg = cfg_dir.to_str().unwrap();
        let adc = cfg_dir.join("application_default_credentials.json");
        let real =
            |pairs: &[(&str, &str)]| credentials_path_with(env_of(pairs), false, Path::is_file);

        assert_eq!(
            real(&[(CLOUDSDK_CONFIG_ENV, cfg)]),
            None,
            "absent: no credential"
        );

        std::fs::create_dir(&adc).unwrap();
        assert_eq!(
            real(&[(CLOUDSDK_CONFIG_ENV, cfg)]),
            None,
            "a directory is not a credential"
        );
        std::fs::remove_dir(&adc).unwrap();

        std::fs::write(&adc, "{}").unwrap();
        assert_eq!(real(&[(CLOUDSDK_CONFIG_ENV, cfg)]), Some(adc.clone()));

        // gcloud's default layout under an injected home, so the real HOME is never read.
        let home = dir.join("home");
        let default_dir = home.join(".config").join("gcloud");
        std::fs::create_dir_all(&default_dir).unwrap();
        let home_str = home.to_str().unwrap();
        assert_eq!(real(&[("HOME", home_str)]), None);
        let default_adc = default_dir.join("application_default_credentials.json");
        std::fs::write(&default_adc, "{}").unwrap();
        assert_eq!(real(&[("HOME", home_str)]), Some(default_adc));

        // A set CLOUDSDK_CONFIG replaces the default directory, it does not add to it:
        // gcloud would not look in ~/.config/gcloud either.
        let empty_cfg = dir.join("empty-cfg");
        std::fs::create_dir_all(&empty_cfg).unwrap();
        assert_eq!(
            real(&[
                (CLOUDSDK_CONFIG_ENV, empty_cfg.to_str().unwrap()),
                ("HOME", home_str)
            ]),
            None
        );

        // A variable naming a missing file is returned as given and fails loudly later.
        let missing = dir.join("missing.json");
        assert_eq!(
            real(&[
                (ADC_CREDENTIALS_ENV, missing.to_str().unwrap()),
                (CLOUDSDK_CONFIG_ENV, cfg)
            ]),
            Some(missing)
        );
    }

    /// Empty and relative values: an empty `CLOUDSDK_CONFIG` is gcloud's default directory,
    /// an empty or relative home leaves nothing to look in.
    #[test]
    fn empty_and_relative_locations_are_absent() {
        assert_eq!(
            first_candidate(&[(CLOUDSDK_CONFIG_ENV, ""), ("HOME", "/home/op")], false),
            Some(PathBuf::from(
                "/home/op/.config/gcloud/application_default_credentials.json"
            ))
        );
        assert_eq!(first_candidate(&[("HOME", "")], false), None);
        assert_eq!(first_candidate(&[("HOME", "relative/home")], false), None);
        assert_eq!(first_candidate(&[("APPDATA", "Roaming")], true), None);
        assert_eq!(first_candidate(&[], false), None);
        assert_eq!(
            first_candidate(&[(CLOUDSDK_CONFIG_ENV, "rel-cfg")], false),
            Some(Path::new("rel-cfg").join("application_default_credentials.json")),
            "CLOUDSDK_CONFIG is taken as given, as gcloud takes it"
        );
    }

    #[tokio::test]
    async fn exchanges_jwt_for_access_token_and_caches() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(POST)
                .path("/token")
                .body_includes("grant_type=")
                .body_includes("assertion=");
            then.status(200)
                .json_body(serde_json::json!({ "access_token": "tok-1", "expires_in": 3600 }));
        });
        let creds = sample_credentials(&format!("{}/token", server.base_url()));
        let mut src = GoogleOAuthTokenSource::new(
            creds,
            crate::http_client::test_client(),
            SCOPE_CLOUD_PLATFORM,
        )
        .unwrap();
        let t1 = src.access_token().await.unwrap();
        assert_eq!(t1, "tok-1");
        // Second call hits the cache: the endpoint mock must have seen exactly one request.
        let t2 = src.access_token().await.unwrap();
        assert_eq!(t2, "tok-1");
        mock.assert_calls(1);
    }

    /// The expiry handed back is the one the cache honours, and it respects the margin:
    /// the Postgres store rebuilds its pool on this instant, so a wrong one is a login
    /// failure an hour later.
    #[tokio::test]
    async fn expiry_is_reported_and_carries_the_refresh_margin() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(POST).path("/token");
            then.status(200)
                .json_body(serde_json::json!({ "access_token": "tok-1", "expires_in": 3600 }));
        });
        let creds = sample_credentials(&format!("{}/token", server.base_url()));
        let mut src = GoogleOAuthTokenSource::new(
            creds,
            crate::http_client::test_client(),
            SCOPE_CLOUD_PLATFORM,
        )
        .unwrap();
        let before = Instant::now();
        let (_, expires_at) = src.access_token_with_expiry().await.unwrap();
        // The deadline is measured from when the token was minted, so from `before` it is
        // the margin-adjusted TTL plus however long the exchange took. What must hold is
        // that it lands a full margin short of the token's real 3600s expiry.
        let ttl = expires_at.duration_since(before);
        assert!(
            ttl < Duration::from_secs(3600),
            "token handed out up to its own expiry, with no margin: {ttl:?}"
        );
        assert!(
            ttl >= Duration::from_secs(3600 - TOKEN_CACHE_MARGIN.as_secs()),
            "refresh margin larger than the one documented: {ttl:?}"
        );
        // The cached call reports the same deadline rather than extending it.
        let (_, again) = src.access_token_with_expiry().await.unwrap();
        assert_eq!(expires_at, again);
    }

    #[tokio::test]
    async fn token_endpoint_transport_failure_is_unavailable() {
        let creds = sample_credentials("http://127.0.0.1:9/token");
        let mut src = GoogleOAuthTokenSource::new(
            creds,
            crate::http_client::test_client(),
            SCOPE_CLOUD_PLATFORM,
        )
        .unwrap();
        let err = src.access_token().await.unwrap_err();
        assert!(matches!(err, GoogleAuthError::Unavailable(_)), "{err:?}");
    }

    #[tokio::test]
    async fn token_endpoint_http_error_is_backend() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(POST).path("/token");
            then.status(401)
                .json_body(serde_json::json!({ "error": "invalid_grant" }));
        });
        let creds = sample_credentials(&format!("{}/token", server.base_url()));
        let mut src = GoogleOAuthTokenSource::new(
            creds,
            crate::http_client::test_client(),
            SCOPE_CLOUD_PLATFORM,
        )
        .unwrap();
        let err = src.access_token().await.unwrap_err();
        assert!(matches!(err, GoogleAuthError::Backend(_)), "{err:?}");
    }

    #[tokio::test]
    async fn authorized_user_uses_refresh_token_grant_and_caches() {
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(POST)
                .path("/token")
                .body_includes("grant_type=refresh_token")
                .body_includes("client_id=client-1")
                .body_includes("client_secret=secret-1")
                .body_includes("refresh_token=refresh-1");
            then.status(200)
                .json_body(serde_json::json!({ "access_token": "tok-au", "expires_in": 3600 }));
        });
        let creds = sample_authorized_user(&format!("{}/token", server.base_url()));
        let mut src = GoogleOAuthTokenSource::new(
            creds,
            crate::http_client::test_client(),
            SCOPES_CLOUD_SQL_LOGIN,
        )
        .unwrap();
        assert_eq!(src.access_token().await.unwrap(), "tok-au");
        assert_eq!(src.access_token().await.unwrap(), "tok-au");
        mock.assert_calls(1); // second call hits the cache
    }

    /// Form-encoded scope values, as `reqwest`'s `.form()` writes them: `:` and `/` are
    /// percent-encoded and the separating space becomes `+`. Spelled out rather than
    /// computed so the test states what is on the wire instead of restating the code.
    const CLOUD_PLATFORM_FORM: &str = "https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcloud-platform";
    const SQL_LOGIN_FORM: &str = "https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fsqlservice.login";

    /// The scope reaches the wire on the **refresh-token** grant too, not only in the
    /// service-account JWT's signed claim.
    ///
    /// Without this, `GoogleOAuthTokenSource`'s per-caller scope was true of one grant
    /// and inert on the other, so an authorized-user ADC handed both consumers the same
    /// token carrying whatever the ADC happened to be granted. Sending it makes the ask
    /// explicit: RFC 6749 section 6 treats `scope` on a refresh grant as a narrowing
    /// request, and Google answers `invalid_scope` when the scope was never granted, so
    /// a Cloud SQL login fails at the token endpoint naming the scope rather than at the
    /// database as opaque authentication noise.
    ///
    /// The whole body is asserted, not a fragment, and both callers are exercised: a
    /// `scope` hardcoded to one consumer's constant would pass one half and fail the
    /// other. The body is deterministic because the parameter vector is built in order.
    #[tokio::test]
    async fn the_callers_scope_is_sent_on_the_refresh_grant() {
        let server = MockServer::start();
        let grant = "grant_type=refresh_token&client_id=client-1&client_secret=secret-1\
                     &refresh_token=refresh-1";
        let sql = server.mock(|when, then| {
            when.method(POST).path("/sql").body(format!(
                "{grant}&scope={CLOUD_PLATFORM_FORM}+{SQL_LOGIN_FORM}"
            ));
            then.status(200)
                .json_body(serde_json::json!({ "access_token": "tok-sql", "expires_in": 3600 }));
        });
        let vertex = server.mock(|when, then| {
            when.method(POST)
                .path("/vertex")
                .body(format!("{grant}&scope={CLOUD_PLATFORM_FORM}"));
            then.status(200)
                .json_body(serde_json::json!({ "access_token": "tok-vertex", "expires_in": 3600 }));
        });

        let mut store_side = GoogleOAuthTokenSource::new(
            sample_authorized_user(&format!("{}/sql", server.base_url())),
            crate::http_client::test_client(),
            SCOPES_CLOUD_SQL_LOGIN,
        )
        .unwrap();
        assert_eq!(store_side.access_token().await.unwrap(), "tok-sql");
        sql.assert_calls(1);

        let mut embedder_side = GoogleOAuthTokenSource::new(
            sample_authorized_user(&format!("{}/vertex", server.base_url())),
            crate::http_client::test_client(),
            SCOPE_CLOUD_PLATFORM,
        )
        .unwrap();
        assert_eq!(embedder_side.access_token().await.unwrap(), "tok-vertex");
        vertex.assert_calls(1);
    }

    /// The regression this consolidation exists for: an authorized-user ADC file is a
    /// credential the **store** can use, not just the embedder. The old
    /// `CloudSqlTokenSource` deserialized service-account JSON only and refused this file.
    #[test]
    fn an_authorized_user_adc_file_loads_for_the_cloud_sql_path() {
        let dir = crate::test_util::ScratchDir::new("lambo-adc");
        let path = dir.join("application_default_credentials.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "type": "authorized_user",
                "client_id": "client-1",
                "client_secret": "secret-1",
                "refresh_token": "refresh-1",
                "quota_project_id": "mooshik",
            })
            .to_string(),
        )
        .unwrap();
        let creds = load_credentials(&path).expect("ADC must load for the Cloud SQL path");
        assert!(matches!(creds, GoogleCredentials::AuthorizedUser { .. }));
        assert_eq!(creds.project_id().as_deref(), Some("mooshik"));
        let src = GoogleOAuthTokenSource::new(
            creds,
            crate::http_client::test_client(),
            SCOPES_CLOUD_SQL_LOGIN,
        )
        .unwrap();
        // Minting a JWT is a service-account act; an ADC file says so rather than panicking.
        assert!(matches!(
            src.mint_jwt(),
            Err(GoogleAuthError::Unavailable(_))
        ));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn an_unknown_credential_type_is_named() {
        let dir = crate::test_util::ScratchDir::new("lambo-cred");
        let path = dir.join("external.json");
        std::fs::write(&path, r#"{"type":"external_account"}"#).unwrap();
        let err = load_credentials(&path).unwrap_err();
        assert!(format!("{err}").contains("external_account"), "{err}");
        std::fs::remove_file(&path).ok();
    }
}
