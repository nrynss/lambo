//! Repository-scoped local path identity (#129). No filesystem access.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;

use crate::graph::canonical::{
    canonicalize_in_call, name_leg, ordered_stems, text_key, CanonicalizeResult, TextKind,
};
use crate::graph::ConceptMatch;
use crate::graph::Graph;
use crate::types::{ConceptType, LamboError, Node, NodeId};

/// Disjoint from legacy canonical keys: their Unicode lowercase normalization
/// cannot produce the ASCII uppercase letters in this prefix.
pub const RESOURCE_KEY_PREFIX: &str = "RepoResource:v1:";

/// The longest `repo_scope`, in bytes. A scoped key holds the scope and the
/// path, and SQLite and CockroachDB index the key itself (PostgreSQL indexes
/// a digest of it, #323). The cap keeps the scope from being what makes an
/// entry long; it does not bound the entry, since the path can still be as
/// long as any content, exactly as a legacy key can. A real remote id
/// (`host/owner/repo`) is far shorter.
pub const MAX_REPO_SCOPE_BYTES: usize = 512;

/// Invisible format characters a scope may not hold anywhere: zero-width
/// space, non-joiner and joiner, word joiner, byte-order mark, soft hyphen,
/// and the bidirectional marks and controls. Two scopes that differ only by
/// one would look alike and key differently.
const INVISIBLE: &[char] = &[
    '\u{00AD}', '\u{061C}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{202A}',
    '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2060}', '\u{2066}', '\u{2067}', '\u{2068}',
    '\u{2069}', '\u{FEFF}',
];

/// Check a caller-asserted repository identity without interpreting it:
/// nonempty after trimming, at most [`MAX_REPO_SCOPE_BYTES`], and with no
/// whitespace, control or invisible format character inside (the ends are
/// trimmed). The MCP and CLI surfaces report the message as a parameter
/// error.
pub fn check_repo_scope(scope: &str) -> Result<(), String> {
    let trimmed = scope.trim();
    if trimmed.is_empty() {
        return Err("repo_scope must not be empty or whitespace".into());
    }
    if scope.len() > MAX_REPO_SCOPE_BYTES {
        return Err(format!(
            "repo_scope exceeds {MAX_REPO_SCOPE_BYTES} bytes ({} given); send a short \
             stable repository id such as host/owner/repo",
            scope.len()
        ));
    }
    if let Some(c) = trimmed
        .chars()
        .find(|c| c.is_whitespace() || c.is_control() || INVISIBLE.contains(c))
    {
        return Err(format!(
            "repo_scope contains a disallowed character (U+{:04X}): a repository id has no \
             whitespace, control or invisible characters",
            c as u32
        ));
    }
    crate::surface::validate::check_size("repo_scope", scope)
}

/// [`check_repo_scope`] for the library write paths, which refuse a bad
/// scope as [`LamboError::Config`] before anything is written.
pub fn validate_repo_scope(scope: Option<&str>) -> Result<(), LamboError> {
    scope.map_or(Ok(()), |s| check_repo_scope(s).map_err(LamboError::Config))
}

/// The check the apply path makes (the graph's write functions, and a
/// stored intent at replay): a given scope is nonempty after trimming. The
/// full [`check_repo_scope`] runs once, on the call path (the MCP and CLI
/// surfaces and every `Memory` write entry point), before the ack; a row a
/// build accepted is not re-judged by a later build's stricter rules, which
/// would fail a write already acknowledged.
pub(crate) fn require_repo_scope(scope: Option<&str>) -> Result<(), LamboError> {
    let Some(scope) = scope else { return Ok(()) };
    if scope.trim().is_empty() {
        return Err(LamboError::Config(
            "a repo_scoped intent carries an empty repo_scope".into(),
        ));
    }
    Ok(())
}

/// `s` starts with `prefix` and a non-whitespace character follows it: `/`
/// alone, `/ note` and `~ 5 minutes` are not anchored paths.
fn anchored(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .and_then(|rest| rest.chars().next())
        .is_some_and(|c| !c.is_whitespace())
}

/// An explicitly anchored local path: `./`, `../`, `.\`, `..\`, a root `/` or
/// `\`, `~/` or `~\`, or a drive (`C:\`, `C:/`), each followed by a
/// non-whitespace character. The anchor is what lets such a path hold spaces.
fn is_anchored_path(s: &str) -> bool {
    let b = s.as_bytes();
    let drive = b.len() >= 4
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'/' | b'\\')
        && !(b[3] as char).is_whitespace();
    drive
        || ["./", "../", ".\\", "..\\", "~/", "~\\", "/", "\\"]
            .iter()
            .any(|p| anchored(s, p))
}

/// The text a predicate looks at: trimmed, without a trailing line reference
/// (`:12`, `#L12`), as the shared-layer refusal reads it.
fn path_text(content: &str) -> &str {
    crate::surface::validate::strip_line_reference(content.trim())
}

fn rejected(s: &str) -> bool {
    // Only separators (`/`, `\\`) is no path.
    s.trim_matches(['/', '\\']).is_empty()
        || s.chars().any(char::is_control)
        || s.contains("://")
        || crate::surface::validate::is_scp_like(s)
}

/// A local path in an **explicit Resource** context (a `resource` concept,
/// an action's `produces` and `modifies`): an anchored path (see
/// `is_anchored_path`); else, with no whitespace, a separated name whose
/// first segment is not domain-like (`src/main.rs`, `docs/reference`), or a
/// lone file name the shared-layer refusal recognizes (`README.md`,
/// `Makefile`, `.env`). URI, scp and domain-led remote names are not paths.
/// Slash prose (`TCP/IP`) passes here, where the caller said Resource; see
/// [`is_inferred_path`] for text whose type is inferred.
pub fn is_path_like(content: &str) -> bool {
    let s = path_text(content);
    if rejected(s) {
        return false;
    }
    if is_anchored_path(s) {
        return true;
    }
    if s.chars().any(char::is_whitespace) {
        return false;
    }
    if s.contains(['/', '\\']) {
        let first = s.split(['/', '\\']).next().unwrap_or(s);
        // Domain-led remote names need an explicit ./ to be local.
        return !first.trim_start_matches('.').contains('.');
    }
    crate::surface::validate::is_bare_relative_path(s)
}

/// A local path where the type is **inferred** (an action `depends_on`
/// entry, a `parent_of` end the call does not declare, a reference): only
/// an anchored path or what the shared-layer refusal calls a bare relative
/// path (a file name, a dotfile, a known extensionless file, a directory
/// with a trailing separator). `TCP/IP`, `CI/CD`, `I/O`, `and/or` and a
/// directory named without a trailing separator (`docs/reference`) are not.
pub fn is_inferred_path(content: &str) -> bool {
    let s = path_text(content);
    !rejected(s) && (is_anchored_path(s) || crate::surface::validate::is_bare_relative_path(s))
}

/// The scoped key of `content` in `repo_scope`, whatever the predicates say:
/// trimmed NFC scope and path; the path without a trailing line reference
/// (`:12`, `#L12`), so `src/main.rs:12` and `src/main.rs` are one file; the
/// path's trailing separators folded so `docs/` and `docs` are one
/// directory. Callers decide whether the content is a scoped path. The
/// concept's content keeps the spelling its first write used.
pub(crate) fn scoped_key_unchecked(content: &str, repo_scope: &str) -> String {
    let scope: String = repo_scope.trim().nfc().collect();
    let mut path: String = path_text(content).nfc().collect();
    while path.len() > 1 && path.ends_with(['/', '\\']) {
        path.pop();
    }
    format!(
        "{RESOURCE_KEY_PREFIX}{}",
        serde_json::to_string(&[scope, path]).expect("strings serialize")
    )
}

/// Collision-free tuple encoding, with case and path component order intact.
/// No stemming, synonyms or filesystem normalization applies. `None` without
/// a scope or for content that is not [`is_path_like`].
pub fn scoped_resource_key(content: &str, repo_scope: Option<&str>) -> Option<String> {
    let scope = repo_scope?;
    is_path_like(content).then(|| scoped_key_unchecked(content, scope))
}

/// The `(repo_scope, path)` a [`scoped_resource_key`] encodes, or `None` for
/// any other key (a legacy canonical key, or one this build cannot parse).
pub fn scoped_key_parts(key: &str) -> Option<(String, String)> {
    let tuple = key.strip_prefix(RESOURCE_KEY_PREFIX)?;
    let [repo, path]: [String; 2] = serde_json::from_str(tuple).ok()?;
    Some((repo, path))
}

/// The repository a scoped key names, for display (recall labels, ambiguity
/// candidates). `None` for an unscoped concept.
pub fn repo_scope_of_key(key: &str) -> Option<String> {
    scoped_key_parts(key).map(|(repo, _)| repo)
}

/// Whether `key` is a repository-scoped key.
pub fn is_scoped_key(key: &str) -> bool {
    key.starts_with(RESOURCE_KEY_PREFIX)
}

/// The concept `content` names under its legacy key, when that concept is
/// not an unscoped path ([`is_path_hub`]): a Logic `config.toml`, an Entity
/// `TCP/IP` or an action that is a sentence stays reachable by text under a
/// scope, while an unscoped path Resource (a hub several repositories may
/// have joined) does not.
///
/// Inferred text is a label, so it is asked as an `Entity` (#375): a durable
/// name takes it in any word order, and by text it is the statement written
/// in its own words, else the label with its key. The match may therefore
/// still be a Logic in the text's own order.
///
/// Resources are dropped **before** the two legs are judged (#403), as the
/// reference resolver drops them: an unscoped Resource in another word
/// order does not make the text ambiguous here. A statement in the text's
/// order beside an `Entity` in another order does, and is refused
/// ([`crate::types::ReferenceRefusalKind::AmbiguousText`]). This answer
/// only decides between the scoped and the legacy key; the lookup that
/// follows under the legacy key ([`canonicalize_keyed`]) sees the Resources
/// again and refuses a text they make ambiguous.
pub(crate) fn legacy_non_resource(
    content: &str,
    graph: &Graph,
) -> Result<Option<NodeId>, LamboError> {
    let non_resource =
        |node: &NodeId| matches!(graph.node(*node), Some(Node::Concept(c)) if !is_path_hub(c));
    if let Some(CanonicalizeResult::Matched { node, .. }) =
        name_leg(content, ConceptType::Entity, graph)?
    {
        return Ok(Some(node).filter(non_resource));
    }
    let key = text_key(content, graph);
    let order = ordered_stems(content);
    let exact = graph
        .match_exact(&key, &order, &HashSet::new())
        .filter(non_resource);
    let label = graph.match_label(&key).filter(non_resource);
    match ConceptMatch::of(exact, label) {
        ConceptMatch::One(node) => Ok(Some(node)),
        ConceptMatch::None => Ok(None),
        ConceptMatch::Ambiguous { label, statement } => {
            let side = |node| crate::surface::resolve::text_match(graph, node, false);
            Err(crate::surface::resolve::ambiguous_text(
                content,
                side(label),
                side(statement),
            ))
        }
    }
}

/// Whether `c` is a Resource that inferred text and a reference do not
/// reach under a repository scope (#129): one several repositories may have
/// joined. That is a `Resource` under a plain key, and an action (#385)
/// whose whole text is a path ([`is_bare_path`]), recorded without a scope.
/// Any other action is a sentence and no path, so it stays reachable by its
/// text.
pub(crate) fn is_path_hub(c: &crate::types::Concept) -> bool {
    c.concept_type == ConceptType::Resource && (!c.is_action() || is_bare_path(&c.content))
}

/// Whether `content` is a path and nothing else: [`is_path_like`], with no
/// whitespace in it (`src/main.rs`, `README.md:12`). An action text with
/// whitespace is a sentence, even one that starts with a path (#385).
fn is_bare_path(content: &str) -> bool {
    is_path_like(content) && !content.trim().chars().any(char::is_whitespace)
}

/// How inferred text keys under a scope. `T` names a concept that answers to
/// the text: a stored one's id, or, where a call's planned concepts count
/// too, the dry run's [`End`](crate::graph::derive::End).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Inferred<T = NodeId> {
    /// The scoped key: an existing or planned scoped path, or a new one.
    Scoped(String),
    /// The legacy key: an existing non-Resource concept, or new prose.
    Legacy,
    /// Both an existing scoped path and an existing non-Resource concept
    /// answer to the text: the caller refuses it as ambiguous.
    Ambiguous(Vec<T>),
}

/// The identity of text whose type is inferred (#129), under
/// `repo_scope`: the scoped path when one exists (in `graph`, or `planned`
/// earlier in the same call), a non-Resource concept under the legacy key,
/// [`Inferred::Ambiguous`] when both exist; with neither, a new scoped path
/// if the text [`is_inferred_path`], else new legacy text.
pub(crate) fn infer_identity(
    content: &str,
    graph: &Graph,
    repo_scope: &str,
    planned: impl Fn(&str) -> Option<NodeId>,
) -> Result<Inferred, LamboError> {
    Ok(infer_from(
        content,
        repo_scope,
        |k| graph.concept_by_key(k).or_else(|| planned(k)),
        legacy_non_resource(content, graph)?,
    ))
}

/// The rule of [`infer_identity`] over whatever holds the concepts:
/// `scoped` finds the one with a scoped key, and `legacy_hit` is the
/// non-Resource concept `content` names under its legacy key, if any. A
/// derive's dry run asks it with the call's planned concepts beside the
/// graph (`crate::graph::derive::plan`).
pub(crate) fn infer_from<T>(
    content: &str,
    repo_scope: &str,
    scoped: impl Fn(&str) -> Option<T>,
    legacy_hit: Option<T>,
) -> Inferred<T> {
    let key = is_path_like(content).then(|| scoped_key_unchecked(content, repo_scope));
    let scoped_hit = key.as_deref().and_then(scoped);
    match (scoped_hit, legacy_hit) {
        (Some(a), Some(b)) => Inferred::Ambiguous(vec![a, b]),
        (Some(_), None) => Inferred::Scoped(key.expect("a hit has a key")),
        (None, Some(_)) => Inferred::Legacy,
        (None, None) if is_inferred_path(content) => {
            Inferred::Scoped(scoped_key_unchecked(content, repo_scope))
        }
        (None, None) => Inferred::Legacy,
    }
}

/// Canonicalize `content`, declared as `kind`, under an already decided
/// identity: the scoped key when `scoped_key` is given (an exact key lookup,
/// no synonyms, no durable name and no word order: a scoped key belongs to
/// one path Resource), else the legacy canonicalizer
/// ([`canonicalize_in_call`]) with the concepts this call has created so
/// far. A caller that has written nothing (an ack, a plan) passes an empty
/// set.
pub(crate) fn canonicalize_keyed(
    content: &str,
    graph: &Graph,
    kind: ConceptType,
    created_this_call: &HashSet<NodeId>,
    scoped_key: Option<String>,
) -> Result<CanonicalizeResult, LamboError> {
    match scoped_key {
        Some(key) => Ok(match graph.concept_by_key(&key) {
            Some(node) => CanonicalizeResult::Matched { key, node },
            None => CanonicalizeResult::Unmatched { key },
        }),
        None => canonicalize_in_call(content, kind, created_this_call, graph),
    }
}

/// The explicit-context identity: a Resource that [`is_path_like`] under a
/// scope takes its scoped key; anything else its legacy key.
///
/// An explicit Resource never takes an existing plain concept's legacy key,
/// even for loosely path-like text (`scripts/build`), because that concept
/// may be another repository's: joining it would re-join repositories.
/// So a loosely path-like name that an inferred `depends_on` met first (as
/// plain text) and a later `produces` (scoped) are two concepts; spelled as
/// a clear path (`./scripts/build`, `scripts/build/`) both are scoped
/// (#129).
pub(crate) fn canonicalize_resource(
    content: &str,
    graph: &Graph,
    kind: ConceptType,
    repo_scope: Option<&str>,
) -> Result<CanonicalizeResult, LamboError> {
    let key = if kind == ConceptType::Resource {
        scoped_resource_key(content, repo_scope)
    } else {
        None
    };
    // `record_action` plans against the graph and writes afterwards, so no
    // concept of the call exists yet when this runs.
    canonicalize_keyed(content, graph, kind, &HashSet::new(), key)
}

/// Which stored concept the `action` text of a `record_action` is (#385).
///
/// An action's text is a sentence ([`TextKind::Action`]): it is a stored
/// concept only in that concept's own word order, of whatever type, through
/// a durable name too ([`crate::graph::canonical::canonicalize`]), and it is
/// never ambiguous. `Unmatched` carries the key a new action is stored
/// under, its action key ([`crate::graph::stored_key::action_key`]).
///
/// Under a `repo_scope`, a text that [`is_path_like`] is treated in one of
/// two ways. Without one, it is a sentence like any other action text.
///
/// * With no whitespace in it (`src/main.rs`, `README.md:12`) it is the
///   repository's path, a label under its scoped key
///   ([`canonicalize_resource`]). A scoped key is the exact path but for a
///   line reference, so it never joins two paths.
/// * With whitespace (`/etc/app.conf now listens on 0.0.0.0:443`) it is a
///   sentence. A build before #385 stored such a text under the scoped key,
///   which drops a trailing line reference, so the `:443` text and the
///   `:80` text were one Resource. When no other concept is the text, a
///   Resource under that key is, if it has the text's word order: an
///   upgrade then duplicates nothing. The action is asked first, so a path
///   stored for the same text later (a `produces`, `modifies` or
///   `depends_on` text) does not take over the action's.
pub(crate) fn canonicalize_action(
    content: &str,
    graph: &Graph,
    repo_scope: Option<&str>,
) -> Result<CanonicalizeResult, LamboError> {
    let scoped = scoped_resource_key(content, repo_scope);
    if scoped.is_some() && is_bare_path(content) {
        return canonicalize_resource(content, graph, ConceptType::Resource, repo_scope);
    }
    let as_action = canonicalize_in_call(content, TextKind::Action, &HashSet::new(), graph);
    if !matches!(as_action, Ok(CanonicalizeResult::Matched { .. }))
        && let Some(key) = scoped
        && let Some(node) = graph.concept_by_key(&key)
        && matches!(graph.node(node), Some(Node::Concept(c))
            if ordered_stems(&c.content) == ordered_stems(content))
    {
        return Ok(CanonicalizeResult::Matched { key, node });
    }
    as_action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::canonical::canonical_key;

    #[test]
    fn repo_path_predicate_is_syntactic_and_platform_independent() {
        for path in [
            "docs/reference",
            "src/main.rs",
            "README.md",
            "Makefile",
            ".env",
            "a\\b",
            "/tmp/file name",
            "./file name",
            "../a",
            "C:\\a b",
            "~/.config/a",
            "and/or",
            "./src.old/main.rs",
        ] {
            assert!(is_path_like(path), "{path:?}");
        }
        for prose in [
            "a decision",
            "file name.rs",
            "https://host/a.rs",
            "git@host:a.rs",
            "github.com/a/b",
            "src.old/a.rs",
            "example.com",
            "Node.js",
            "",
            "a\nb",
            // An anchor needs a non-space character after it.
            "~ 5 minutes",
            "/ note",
            "/",
            "~",
        ] {
            assert!(!is_path_like(prose), "{prose:?}");
        }
        // A line reference does not hide a path.
        for path in ["src/main.rs:12", "README.md:3:5", "README.md#L12-L20"] {
            assert!(is_path_like(path) && is_inferred_path(path), "{path:?}");
        }
    }

    /// Where the type is inferred, only a file-like name, a
    /// trailing-separator directory or an anchored path is a path; slash
    /// prose and a bare directory name are not.
    #[test]
    fn inferred_paths_exclude_slash_prose_and_bare_directories() {
        for path in [
            "README.md",
            "src/main.rs",
            "docs/reference/",
            ".env",
            "Makefile",
            "./run.sh",
            "/etc/hosts",
            "~/.config/a",
            "./file name",
        ] {
            assert!(is_inferred_path(path), "{path:?}");
        }
        for not in [
            "TCP/IP",
            "CI/CD",
            "I/O",
            "and/or",
            "docs/reference",
            "src",
            "~ 5 minutes",
            "/ note",
            "a decision",
        ] {
            assert!(!is_inferred_path(not), "{not:?}");
        }
        // Explicit Resource context still takes slash names.
        assert!(is_path_like("TCP/IP") && is_path_like("docs/reference"));
    }

    /// A directory's trailing separators fold, so `docs/` and
    /// `docs` are one scoped key.
    #[test]
    fn directory_keys_fold_trailing_separators() {
        let k = |p: &str| scoped_key_unchecked(p, "r");
        assert_eq!(k("docs/"), k("docs"));
        assert_eq!(k("docs\\"), k("docs"));
        assert_eq!(k("docs//"), k("docs"));
        assert_ne!(k("/"), k(""));
        assert_eq!(
            scoped_resource_key("docs/reference/", Some("r")),
            Some(k("docs/reference"))
        );
        // A trailing line reference names the file.
        for spelled in [
            "src/main.rs:12",
            "src/main.rs:12:5",
            "src/main.rs#L3-L5",
            " src/main.rs ",
        ] {
            assert_eq!(k(spelled), k("src/main.rs"), "{spelled}");
        }
    }

    #[test]
    fn structured_repo_keys_preserve_case_order_and_delimiter_boundaries() {
        let key = |repo: &str, path: &str| scoped_resource_key(path, Some(repo)).unwrap();
        assert_ne!(key("a", "src/a_b.rs"), key("a", "src/b_a.rs"));
        assert_ne!(key("a", "src/Main.rs"), key("a", "src/main.rs"));
        assert_ne!(key("a", "src/main.rs"), key("b", "src/main.rs"));
        assert_ne!(key("a\",\"src", "main.rs"), key("a", "src/main.rs"));
        assert_ne!(key("a", "./src/main.rs"), key("a", "src/main.rs"));
        assert_ne!(key("a", "/src/main.rs"), key("a", "src/main.rs"));
        let encoded = key("a", "src/main.rs");
        assert!(!canonical_key(&encoded, |_| None).starts_with(RESOURCE_KEY_PREFIX));
        let parts: Vec<String> =
            serde_json::from_str(encoded.strip_prefix(RESOURCE_KEY_PREFIX).unwrap()).unwrap();
        assert_eq!(parts, ["a", "src/main.rs"]);
        assert_eq!(
            scoped_key_parts(&encoded),
            Some(("a".to_string(), "src/main.rs".to_string()))
        );
        assert_eq!(repo_scope_of_key("main rs src"), None);
        assert_eq!(repo_scope_of_key("RepoResource:v1:not json"), None);
    }

    #[test]
    fn repo_keys_normalize_nfc_and_trim_without_interpreting_remotes() {
        assert_eq!(
            scoped_resource_key(" ./cafe\u{301}.rs ", Some(" re\u{301}po ")),
            scoped_resource_key("./café.rs", Some("répo"))
        );
        assert_ne!(
            scoped_resource_key("a.rs", Some("host/owner/repo.git")),
            scoped_resource_key("a.rs", Some("host/owner/repo"))
        );
        assert_eq!(scoped_resource_key("a.rs", None), None);
        assert_eq!(scoped_resource_key("a decision", Some("repo")), None);
    }

    #[test]
    fn invalid_repo_scope_is_refused() {
        // No whitespace, control or invisible character inside.
        for scope in [
            "",
            " \t\n",
            "a\0b",
            "a\u{202e}b",
            "a b",
            "a\tb",
            "a\nb",
            "a\u{200C}b",
            "a\u{200D}b",
            "a\u{200B}b",
            "a\u{FEFF}b",
        ] {
            assert!(validate_repo_scope(Some(scope)).is_err(), "{scope:?}");
        }
        // At most MAX_REPO_SCOPE_BYTES.
        assert!(check_repo_scope(&"a".repeat(MAX_REPO_SCOPE_BYTES)).is_ok());
        let long = check_repo_scope(&"a".repeat(MAX_REPO_SCOPE_BYTES + 1)).unwrap_err();
        assert!(long.contains("512 bytes"), "{long}");
        assert!(validate_repo_scope(Some(" github.com/acme/widgets ")).is_ok());
        assert!(validate_repo_scope(None).is_ok());
        // Replay checks only that a stored scope is nonempty.
        assert!(require_repo_scope(Some("a b")).is_ok());
        assert!(require_repo_scope(Some("  ")).is_err());
    }
}
