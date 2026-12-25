//! Transport-neutral validation of client-supplied strings.
//!
//! Every function here returns its refusal as a plain `String` message. Each
//! surface adapts it: MCP wraps it in a tool-level error, the CLI maps it to a
//! usage exit (`cli::caps::check_size_cli`), and the web portal answers with
//! its own status. The rule and the message text live here once, so the
//! surfaces cannot drift.

use super::limits::{MAX_ACTION_TARGETS, MAX_CONCEPTS_PER_DERIVE, MAX_CONTENT_BYTES};
use crate::graph::canonical::{is_invisible, is_text_required_invisible};

/// Is `c` an invisible character refused by [`check_size`]?
///
/// `char::is_control()` covers **only** C0 (`U+0000–U+001F`) and C1
/// (`U+007F–U+009F`). Every invisible codepoint above that — bidi overrides, the
/// zero-width family, the BOM, the TAGS block, and the blank-rendering fillers —
/// sails straight past it, which is how a `U+202E` RIGHT-TO-LEFT OVERRIDE
/// reached a live `concepts.content` column in a review. Such a
/// character renders as nothing, so a recall context block containing one looks
/// innocuous to a human reviewer while reordering or hiding what the model
/// actually reads: a prompt-injection and spoofing vector, not a cosmetic
/// defect.
///
/// The table lives in [`crate::graph::canonical::INVISIBLE_RANGES`], next to the
/// tokenizer that strips it, because the surface rule and the canonical-key rule
/// are two halves of one policy and a second copy here would drift. This
/// surface refuses everything in it except
/// [`crate::graph::canonical::TEXT_REQUIRED_INVISIBLE`] — the joiners, the
/// variation selectors and the combining grapheme joiner, which legitimate
/// Persian, Indic and emoji text needs. Those stay in `content` and are erased
/// from `canonical_key`, so allowing them cannot fork one concept into two.
///
/// **`U+2028`/`U+2029` are deliberately absent, and that is a decision rather
/// than an oversight.** This table's
/// criterion is *invisibility* — characters that survive human review while
/// changing what the model reads or what the canonical key becomes — and on
/// that criterion the line separators do not qualify for `content`: they render
/// as visible line breaks (that is their entire function), and they cannot fork
/// a canonical key, because [`crate::graph::canonical::normalize_tokens`]
/// splits tokens on `char::is_whitespace()`, whose Unicode `White_Space` set
/// contains both — two contents differing only in `\u{2028}` vs `\n` normalize
/// to one key. Where a *single-line* invariant is the whole point they are
/// refused at the door that promises it — `mcp::server`'s `breaks_one_line`,
/// which guards `agent_id`. **Revisit trigger:** if `normalize_tokens` ever
/// stops splitting on `is_whitespace()` (a narrower splitter re-opens the
/// key-forking question), or if any renderer starts treating them as other
/// than a line break — not merely if `content`'s `\n` policy changes.
fn is_disallowed_format(c: char) -> bool {
    is_invisible(c) && !is_text_required_invisible(c)
}

/// Validate one client string before it reaches the store: refuse it if it is
/// over [`MAX_CONTENT_BYTES`], carries a control character other than
/// tab/newline, **or** carries an invisible character (see
/// `is_disallowed_format`).
///
/// The size cap is the single-process fairness guard. The character checks are
/// data-hygiene and anti-injection ones:
///
/// * a NUL or other C0/C1 control ends up verbatim in a concept's `content`,
///   its canonical key, and every downstream rendering, where it can corrupt
///   terminals, truncate at the NUL, or smuggle ANSI escapes. Tab and newline
///   are the only controls a legitimate multi-line concept needs;
/// * a bidi override, zero-width or blank-rendering character is *invisible*, so
///   it survives human review of a recall context block while changing what the
///   model reads.
///
/// Both are refused here rather than sanitised silently — a validator that
/// rewrites content would make the stored concept differ from what the caller
/// acknowledged writing.
///
/// Names the offending codepoint; never echoes the raw byte. The two messages
/// are deliberately distinct and each states only what it actually enforces:
/// the control message may say "tab and newline are the only ones allowed"
/// because for *control* characters that is exactly true, while the invisible
/// message does not, because the joiners and variation selectors are allowed
/// (an earlier wording claimed the stronger contract for both and the
/// check delivered neither).
///
/// This function is **only half** of the invisible-character policy. It
/// decides what may be *stored*; [`crate::graph::canonical::normalize_tokens`]
/// decides what may reach a *canonical key*, and strips the whole table
/// including the exceptions. Neither is sufficient alone: refusing everything
/// would reject legitimate Persian, Indic and emoji text, and stripping alone
/// would leave a `U+202E` sitting in `content` where a reviewer cannot see it.
pub fn check_size(field: &str, value: &str) -> Result<(), String> {
    if value.len() > MAX_CONTENT_BYTES {
        return Err(format!(
            "{field} exceeds {MAX_CONTENT_BYTES} bytes ({} given)",
            value.len()
        ));
    }
    if let Some(c) = value
        .chars()
        .find(|c| c.is_control() && *c != '\n' && *c != '\t')
    {
        return Err(format!(
            "{field} contains a disallowed control character (U+{:04X}); tab and newline are the \
             only control characters allowed",
            c as u32
        ));
    }
    if let Some(c) = value.chars().find(|c| is_disallowed_format(*c)) {
        return Err(format!(
            "{field} contains a disallowed invisible formatting character (U+{:04X}); bidi \
             overrides, zero-width characters, blank fillers, the BOM and tag characters are \
             refused because they are invisible in review but not to the model (zero-width \
             joiner and non-joiner are allowed, and are stripped from canonical keys)",
            c as u32
        ));
    }
    Ok(())
}

/// Whether `value` is blank: empty after trimming whitespace.
///
/// The one definition of "blank" for every surface: [`require_nonempty`]
/// refuses a blank required string, and a recall by image or vector reads
/// blank text as no text (the MCP and CLI surfaces, and the daemon's choice
/// to skip the recent leg), so the two can never disagree about a value.
pub fn is_blank(value: &str) -> bool {
    value.trim().is_empty()
}

/// Refuse an empty (after trim) required string.
pub fn require_nonempty(field: &str, value: &str) -> Result<(), String> {
    if is_blank(value) {
        return Err(format!("{field} must be a non-empty string"));
    }
    Ok(())
}

/// Refuse a numeric knob outside `lo..=hi`.
///
/// `field` is the surface's own spelling of the knob (`top-k` on the CLI,
/// `top_k` over MCP); the bound and the wording are shared.
pub fn check_in_range<T>(field: &str, value: T, lo: T, hi: T) -> Result<(), String>
where
    T: PartialOrd + std::fmt::Display,
{
    if value < lo || value > hi {
        return Err(format!("{field} must be in {lo}..={hi}"));
    }
    Ok(())
}

/// Refuse a derive carrying more than [`MAX_CONCEPTS_PER_DERIVE`] concepts.
///
/// `count` is every concept the request carries, however the surface collects
/// them (the CLI counts the positional content plus each `--concept`).
pub fn check_concept_count(count: usize) -> Result<(), String> {
    if count > MAX_CONCEPTS_PER_DERIVE {
        return Err(format!(
            "concepts must contain at most {MAX_CONCEPTS_PER_DERIVE} entries"
        ));
    }
    Ok(())
}

/// Refuse a `record_action` whose `produces`, `modifies` and `depends_on`
/// lists hold more than [`MAX_ACTION_TARGETS`] entries between them.
pub fn check_action_targets(total: usize) -> Result<(), String> {
    if total > MAX_ACTION_TARGETS {
        return Err(format!(
            "produces + modifies + depends_on must total at most {MAX_ACTION_TARGETS} \
             entries ({total} given)"
        ));
    }
    Ok(())
}

/// Refuse text that would carry an image concept's suffix into a concept's
/// own content (#22 PR 4): `lambo_derive`'s concepts and
/// `lambo_record_action`'s action, on MCP and the CLI.
///
/// Only `lambo_derive_image` builds that suffix. A text concept whose
/// canonical key holds it can take an image's key before the image is
/// derived, and the image derive is then refused
/// (`LamboError::ImageIdTaken`); refusing the text at the door closes that
/// for every text that is a concept's own content.
///
/// **Only a token that can collide is refused**
/// ([`crate::graph::image::holds_image_suffix`]): after the canonical
/// key's own normalization and stemming, a token exactly `[image:<id>]`
/// with a valid id. That catches `[IMAGE:R17]`, a suffix split by an
/// invisible character, and `[image:rab]s` (which stems to `[image:rab]`; an id
/// with a digit is an unstemmed identifier token since #148).
/// Prose that only mentions the suffix, such as `"see [image: diagram]"`
/// or `"the [image:<id>] suffix"`, is allowed: none of its tokens is a
/// suffix, so it can never share an image's key.
///
/// **References are not checked.** A `parent_of` end or an action's
/// `produces` / `modifies` / `depends_on` entry *names* a concept, and naming
/// an image concept by its content (`"red saree [image:r17]"`) is how a text
/// write links to it (design 5.2). If no such concept exists yet, the
/// reference creates a text concept with that key, and the later image derive
/// is refused with its own message (choose another image id): loud, never a
/// silent image with no vector.
///
/// The message names the field and the rule; it never quotes the value.
pub fn check_no_image_suffix(field: &str, value: &str) -> Result<(), String> {
    if crate::graph::image::holds_image_suffix(value) {
        return Err(format!(
            "{field} may not contain an image suffix ([image:<id>], in any case or spelling): \
             that suffix names an image concept, which only lambo_derive_image creates. To \
             refer to an image concept, name it in parent_of or in an action's produces, \
             modifies or depends_on"
        ));
    }
    Ok(())
}

/// Whether MCP and the CLI take `value` as a derived concept's own content:
/// the checks each runs on it. A stored text can fail them, being older than
/// a check or written by the library or `lambo_derive_image`, and a refusal
/// must not tell a caller to send it.
pub(crate) fn is_writable_content(value: &str) -> bool {
    check_size("", value).is_ok() && !is_blank(value) && check_no_image_suffix("", value).is_ok()
}

/// Is `entry` a bare relative file path (#33 PR 4, design-33 section 3)?
///
/// A shared layer such as `general` is read by every project, so a
/// relative path written there (`README.md`, `src/main.rs`) names a
/// different file in each and joins them into one concept (#129). A write
/// into a layer refuses such an entry before the ack.
///
/// The rule, after trimming and dropping a trailing line reference
/// (`:12`, `:12:5`, `#L12`, `#L12-L20`):
///
/// * never a path: an entry holding whitespace, an absolute path (`/`,
///   `~`, `\`, a drive letter), a URL (`://`), an scp-style remote
///   (`git@host:path`), or a name whose first segment is a domain
///   (`github.com/x/y.md`, a dot inside the segment, not leading);
/// * a path: a `./`, `../`, `.\` or `..\` prefix, or a name with a
///   separator that ends in one (a directory), or whose last segment is a
///   file name: a dotfile (`.env`), a known extensionless file
///   ([`EXTENSIONLESS_FILES`]: `Makefile`, `Dockerfile`, ...), or a stem
///   with a 1-to-10 character alphanumeric extension holding a letter;
/// * a lone name with no separator: only a dotfile, a known extensionless
///   file, or a name whose extension is a source or config one
///   ([`FILE_EXTENSIONS`]), so `crates.io`, `socket.io` and
///   `api.example.com` pass and `lambo.example.toml` does not.
///
/// Product names spelled like files (`Node.js`, `next.js`, `docs.rs`, see
/// [`NOT_FILES`]) pass as a last segment. Prose with slashes (`and/or`,
/// `I/O`, `TCP/IP`, `50/50`, `N/A`) passes: its last segment is no file
/// name. Not caught: a directory named without a trailing separator
/// (`docs/reference`), a lone file name whose extension is not on the
/// list, and a path whose first segment holds a dot inside it, which reads
/// as a domain (`src.old/main.rs`, `v1.2/x.rs`).
pub(crate) fn is_bare_relative_path(entry: &str) -> bool {
    let s = strip_line_reference(entry.trim());
    if s.is_empty() || s.chars().any(char::is_whitespace) || s.contains("://") {
        return false;
    }
    let b = s.as_bytes();
    let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if s.starts_with(['/', '\\', '~']) || (drive && matches!(b[2], b'/' | b'\\')) {
        return false;
    }
    if is_scp_like(s) {
        return false;
    }
    if ["./", "../", ".\\", "..\\"]
        .iter()
        .any(|p| s.starts_with(p))
    {
        return true;
    }
    let mut segments = s.split(['/', '\\']);
    let first = segments.next().unwrap_or(s);
    let separated = s.contains(['/', '\\']);
    if separated {
        // A domain-led name (`github.com/...`) is a remote, not a path here.
        if first.trim_start_matches('.').contains('.') {
            return false;
        }
        if s.ends_with(['/', '\\']) {
            return true;
        }
    }
    let name = s.rsplit(['/', '\\']).next().unwrap_or(s);
    if NOT_FILES.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        return false;
    }
    if is_dotfile(name) || EXTENSIONLESS_FILES.contains(&name) {
        return true;
    }
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() {
        return false;
    }
    if separated {
        (1..=10).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && ext.chars().any(|c| c.is_ascii_alphabetic())
    } else {
        FILE_EXTENSIONS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(ext))
    }
}

/// Source and config file extensions a lone name is a file by.
pub(crate) const FILE_EXTENSIONS: &[&str] = &[
    "md",
    "mdx",
    "markdown",
    "rst",
    "txt",
    "adoc",
    "rs",
    "toml",
    "lock",
    "json",
    "jsonc",
    "json5",
    "yaml",
    "yml",
    "ini",
    "cfg",
    "conf",
    "env",
    "properties",
    "xml",
    "csv",
    "tsv",
    "ts",
    "tsx",
    "mts",
    "cts",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "vue",
    "svelte",
    "astro",
    "html",
    "htm",
    "css",
    "scss",
    "sass",
    "less",
    "py",
    "pyi",
    "ipynb",
    "go",
    "mod",
    "sum",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "bat",
    "sql",
    "java",
    "kt",
    "kts",
    "gradle",
    "scala",
    "groovy",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hpp",
    "hh",
    "m",
    "mm",
    "swift",
    "cs",
    "fs",
    "rb",
    "erb",
    "php",
    "pl",
    "pm",
    "lua",
    "ex",
    "exs",
    "erl",
    "hrl",
    "hs",
    "elm",
    "clj",
    "dart",
    "zig",
    "nim",
    "nix",
    "tf",
    "tfvars",
    "hcl",
    "proto",
    "graphql",
    "gql",
    "patch",
    "diff",
    "log",
    "pem",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "svg",
    "webp",
    "pdf",
    "wasm",
];

/// File names without an extension that are files all the same.
pub(crate) const EXTENSIONLESS_FILES: &[&str] = &[
    "Makefile",
    "makefile",
    "GNUmakefile",
    "Dockerfile",
    "Containerfile",
    "Justfile",
    "justfile",
    "Rakefile",
    "Gemfile",
    "Procfile",
    "Vagrantfile",
    "Brewfile",
    "Pipfile",
    "Jenkinsfile",
    "Caddyfile",
    "Tiltfile",
    "Earthfile",
    "LICENSE",
    "COPYING",
    "NOTICE",
    "README",
    "CHANGELOG",
    "CODEOWNERS",
    "AUTHORS",
    "CONTRIBUTORS",
    "OWNERS",
];

/// Product and site names spelled like file names.
pub(crate) const NOT_FILES: &[&str] = &[
    "node.js",
    "next.js",
    "nuxt.js",
    "vue.js",
    "three.js",
    "d3.js",
    "react.js",
    "express.js",
    "ember.js",
    "backbone.js",
    "chart.js",
    "p5.js",
    "nest.js",
    "solid.js",
    "alpine.js",
    "docs.rs",
    "bun.sh",
    "go.dev",
    ".net",
];

/// `entry` without a trailing line reference: `:12`, `:12:5`, `#L12`,
/// `#L12-L20` (or `#L12-20`).
pub(crate) fn strip_line_reference(entry: &str) -> &str {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if let Some((head, tail)) = entry.rsplit_once("#L") {
        let ok = match tail.split_once('-') {
            Some((a, b)) => digits(a) && digits(b.strip_prefix('L').unwrap_or(b)),
            None => digits(tail),
        };
        if ok {
            return head;
        }
    }
    let mut s = entry;
    for _ in 0..2 {
        match s.rsplit_once(':') {
            Some((head, tail)) if digits(tail) && !head.is_empty() => s = head,
            _ => break,
        }
    }
    s
}

/// `user@host:path`, the scp-style remote git takes.
pub(crate) fn is_scp_like(s: &str) -> bool {
    let Some((before, after)) = s.split_once(':') else {
        return false;
    };
    before.contains('@') && !before.contains(['/', '\\']) && !after.starts_with("//")
}

/// `.env`, `.gitignore`: a leading dot and a name after it.
fn is_dotfile(name: &str) -> bool {
    // A letter or digit right after the dot, so `...` and `..x` are not.
    // An extension-shaped name (`.com`, `.md`) is not one either: a
    // dotfile whose name is a file extension or a domain suffix reads as
    // that suffix, not as a file.
    let Some(rest) = name.strip_prefix('.') else {
        return false;
    };
    if !rest.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return false;
    }
    // `.env` is the one listed extension that is a common dotfile too.
    rest.eq_ignore_ascii_case("env")
        || !(FILE_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(rest))
            || DOMAIN_SUFFIXES.iter().any(|e| e.eq_ignore_ascii_case(rest)))
}

/// Domain suffixes that, written alone with a leading dot, name the
/// suffix rather than a dotfile.
const DOMAIN_SUFFIXES: &[&str] = &[
    "com", "org", "net", "io", "dev", "ai", "app", "co", "edu", "gov", "uk", "de", "in", "rs",
];

#[cfg(test)]
mod tests {
    /// #22 PR 4: the image suffix is refused in a concept's own text, raw or
    /// in any spelling that canonicalizes to it, and the value is not quoted.
    #[test]
    fn the_image_suffix_is_refused_in_concept_text_without_quoting_it() {
        check_no_image_suffix("concept.content", "red silk saree, image of it").unwrap();
        check_no_image_suffix("concept.content", "an [image] of [a:b]").unwrap();
        for text in [
            "render 17 [image:r17]",
            "Render 17 [IMAGE:R17]",
            "[ima\u{200B}ge:r17] render",
            // The stemmer strips the trailing `s`, so these stem to `[image:rab]`.
            "render [image:rab]s",
            "render [Image:RAB]S",
        ] {
            let err = check_no_image_suffix("concept.content", text).unwrap_err();
            assert!(err.starts_with("concept.content may not contain"), "{err}");
            assert!(!err.contains("r17") && !err.contains("R17"), "{err}");
            assert!(!err.contains("rab") && !err.contains("RAB"), "{err}");
        }
        // #148: a token holding a digit is an identifier and is not stemmed,
        // so `[image:r17]s` keeps its `s`, is not a suffix and cannot share
        // an image's key.
        check_no_image_suffix("concept.content", "render 17 [image:r17]s").unwrap();
    }

    /// #22 PR 4: prose that only mentions the suffix holds no
    /// token that can collide with an image key, so a concept, an action
    /// and a caption may all carry it.
    #[test]
    fn prose_that_mentions_the_image_suffix_is_allowed() {
        for text in [
            "lambo_derive_image appends the `[image:<id>]` suffix",
            "see [image: diagram]",
            "the `[image:` prefix is reserved",
            "check_no_image_suffix refuses '[image:'",
            "an id is [a-z0-9], so [image:r-17] is not one",
            "[image:] has no id",
        ] {
            check_no_image_suffix("concept.content", text)
                .unwrap_or_else(|e| panic!("{text:?}: {e}"));
            crate::graph::image::check_caption(text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
        }
    }

    use super::*;

    #[test]
    fn oversized_string_is_refused() {
        let big = "A".repeat(MAX_CONTENT_BYTES + 1);
        let err = check_size("query", &big).unwrap_err();
        assert!(err.contains("exceeds"), "{err}");
        assert!(err.contains(&MAX_CONTENT_BYTES.to_string()), "{err}");
        assert!(!err.contains(&big), "must not echo the payload");
    }

    #[test]
    fn control_char_is_refused_by_codepoint() {
        let err = check_size("query", "ok\u{0001}no").unwrap_err();
        assert!(
            err.contains("U+0001"),
            "must name the codepoint, never echo the raw byte: {err}"
        );
        assert!(!err.contains('\u{0001}'), "must not echo U+0001: {err}");
    }

    #[test]
    fn tab_and_newline_are_allowed() {
        check_size("query", "ok\tline\nnext").unwrap();
        check_size("query", "A".repeat(MAX_CONTENT_BYTES).as_str()).unwrap();
    }

    /// `char::is_control()` is C0/C1 only, so the pre-fix validator
    /// let every category-*Cf* codepoint through — a live `lambo_derive` with a
    /// `U+202E` returned `isError:false` and the byte landed in
    /// `concepts.content`. Each case here is one of those, by class.
    #[test]
    fn invisible_format_characters_are_refused_by_codepoint() {
        for (label, bad, codepoint) in [
            ("rtl override", "amount: 100\u{202E}DSU 5", "U+202E"),
            ("lrm", "a\u{200E}b", "U+200E"),
            ("first-strong isolate", "a\u{2066}b", "U+2066"),
            ("pop directional isolate", "a\u{2069}b", "U+2069"),
            ("zero width space", "pass\u{200B}word", "U+200B"),
            ("word joiner", "a\u{2060}b", "U+2060"),
            ("bom", "\u{FEFF}leading", "U+FEFF"),
            ("soft hyphen", "so\u{00AD}ft", "U+00AD"),
            ("tag latin small a", "a\u{E0061}b", "U+E0061"),
            ("language tag", "a\u{E0001}b", "U+E0001"),
            // Invisible but NOT category Cf, so the first pass of the fix
            // missed all of them. U+3164 is the codepoint most used in the wild
            // for invisible smuggling — it is a *letter* as far as Unicode is
            // concerned, and paints nothing.
            ("hangul filler", "a\u{3164}b", "U+3164"),
            ("halfwidth hangul filler", "a\u{FFA0}b", "U+FFA0"),
            ("hangul choseong filler", "a\u{115F}b", "U+115F"),
            ("hangul jungseong filler", "a\u{1160}b", "U+1160"),
            ("braille pattern blank", "a\u{2800}b", "U+2800"),
            ("khmer vowel inherent aq", "a\u{17B4}b", "U+17B4"),
            ("khmer vowel inherent aa", "a\u{17B5}b", "U+17B5"),
            // V1: the range gaps. Each is reserved or deprecated and
            // default-ignorable, so each takes the refuse side its already
            // listed neighbour had. U+180E sits *inside* the widened Mongolian
            // range and must stay refused — widening it for the four free
            // variation selectors must not smuggle the vowel separator into
            // the accepted set with them.
            ("mongolian vowel separator", "a\u{180E}b", "U+180E"),
            ("reserved u+2065", "a\u{2065}b", "U+2065"),
            ("reserved specials", "a\u{FFF0}b", "U+FFF0"),
            ("plane 14, reserved after TAGS", "a\u{E0080}b", "U+E0080"),
            (
                "plane 14, reserved after the selectors supplement",
                "a\u{E01F0}b",
                "U+E01F0",
            ),
        ] {
            let err = check_size("concept.content", bad).unwrap_err();
            assert!(
                err.contains(codepoint),
                "{label}: must name the codepoint {codepoint}, got: {err}"
            );
            assert!(
                !err.chars().any(is_disallowed_format),
                "{label}: must not echo the raw invisible character back: {err}"
            );
            assert!(
                err.contains("invisible formatting character"),
                "{label}: must name the class, got: {err}"
            );
        }
    }

    /// The documented exceptions. ZWNJ/ZWJ carry orthographic meaning in Persian
    /// and Indic scripts and glue emoji sequences together, variation selectors
    /// choose a glyph form, and CGJ separates grapheme clusters; refusing any of
    /// them would reject legitimate concept text, and none can reorder or
    /// conceal a visible character. Arabic number signs are *Cf* but are
    /// ordinary text, not a direction or concealment control.
    #[test]
    fn joiners_and_arabic_number_signs_are_still_allowed() {
        check_size("concept.content", "\u{200C}").unwrap();
        check_size(
            "concept.content",
            "family: \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        )
        .unwrap();
        check_size("concept.content", "\u{0600}12").unwrap();
        // VS16 is what makes a dingbat render as an emoji.
        check_size("concept.content", "love \u{2764}\u{FE0F}").unwrap();
        check_size("concept.content", "ideograph \u{845B}\u{E0100}").unwrap();
        check_size("concept.content", "a\u{034F}b").unwrap();
        // V1: the Mongolian free variation selectors pick a positional glyph
        // variant of the preceding letter, so Mongolian needs them exactly as
        // emoji text needs VS16. All four, either side of the vowel separator
        // that stays refused.
        check_size("concept.content", "\u{1820}\u{180B}").unwrap();
        check_size("concept.content", "\u{1820}\u{180C}").unwrap();
        check_size("concept.content", "\u{1820}\u{180D}").unwrap();
        check_size("concept.content", "\u{1820}\u{180F}").unwrap();
        // Plain multilingual text and emoji are untouched.
        check_size("concept.content", "درخواست — 请求 — request 🚀").unwrap();
    }

    /// Allowing the joiners is only safe because the canonical key
    /// cannot see them. Two strings that render identically must be accepted
    /// *and* collapse to one key — otherwise a caller can mint a second concept
    /// that looks like the first and can never be merged with it.
    ///
    /// This is the half of the policy that lives in
    /// [`crate::graph::canonical::normalize_tokens`]; it is asserted here too
    /// because the surface's decision to accept these characters is only
    /// defensible in combination with it.
    #[test]
    fn characters_this_surface_allows_cannot_fork_a_canonical_key() {
        use crate::graph::canonical::canonical_key;
        let plain = "billing retries change";
        for spoof in [
            "billing\u{200D} retries change",
            "billing\u{200C} retries change",
            "billing\u{FE0F} retries change",
            "billing\u{034F} retries change",
            "billing\u{E0100} retries change",
            // V1: newly accepted, so it must be newly key-invariant too.
            "billing\u{180B} retries change",
            "billing\u{180F} retries change",
        ] {
            check_size("concept.content", spoof)
                .unwrap_or_else(|e| panic!("{spoof:?} must still be accepted: {e}"));
            assert_eq!(
                canonical_key(spoof, |_| None),
                canonical_key(plain, |_| None),
                "an accepted invisible character must not fork the key of text that renders \
                 identically ({spoof:?})"
            );
        }
    }

    /// The control-character message must not claim a contract the check does
    /// not enforce, and the format message must not claim the joiners are
    /// refused (the pre-fix single message overstated both).
    #[test]
    fn refusal_messages_match_what_is_enforced() {
        let control = check_size("query", "a\u{0}b").unwrap_err();
        assert!(
            control.contains("only control characters allowed"),
            "control message must scope its claim to control characters: {control}"
        );
        let format = check_size("query", "a\u{202E}b").unwrap_err();
        assert!(
            format.contains("zero-width joiner and non-joiner are allowed"),
            "format message must name its exceptions: {format}"
        );
    }

    /// The shared wording every surface's refusal carries. Each surface passes
    /// its own field spelling, so the CLI's `top-k` and MCP's `top_k` read
    /// alike apart from the name.
    #[test]
    fn range_and_nonempty_refusals_carry_the_shared_wording() {
        assert_eq!(
            check_in_range("top_k", 0usize, 1, 100).unwrap_err(),
            "top_k must be in 1..=100"
        );
        assert_eq!(
            check_in_range("ttl-seconds", 3601u64, 1, 3600).unwrap_err(),
            "ttl-seconds must be in 1..=3600"
        );
        check_in_range("depth", 0usize, 0, 5).unwrap();
        check_in_range("depth", 5usize, 0, 5).unwrap();
        assert_eq!(
            require_nonempty("focus", " \t\n").unwrap_err(),
            "focus must be a non-empty string"
        );
        require_nonempty("focus", " x ").unwrap();
    }

    /// The two count caps' wording, shared by `lambo derive` /
    /// `lambo record-action` and `lambo_derive` / `lambo_record_action`. The
    /// texts are pinned literally, so a change to either surface's refusal is
    /// a change here.
    #[test]
    fn count_cap_refusals_carry_the_shared_wording() {
        check_concept_count(MAX_CONCEPTS_PER_DERIVE).unwrap();
        assert_eq!(
            check_concept_count(MAX_CONCEPTS_PER_DERIVE + 1).unwrap_err(),
            format!("concepts must contain at most {MAX_CONCEPTS_PER_DERIVE} entries")
        );
        check_action_targets(MAX_ACTION_TARGETS).unwrap();
        assert_eq!(
            check_action_targets(MAX_ACTION_TARGETS + 2).unwrap_err(),
            format!(
                "produces + modifies + depends_on must total at most {MAX_ACTION_TARGETS} \
                 entries ({} given)",
                MAX_ACTION_TARGETS + 2
            )
        );
    }

    /// #33 PR 4 (and its review): what a write into a shared layer
    /// refuses as a bare relative path, and what it lets through. Every
    /// input the review listed is here.
    #[test]
    fn bare_relative_paths_are_told_from_prose_ids_and_absolute_paths() {
        let table: &[(&str, bool)] = &[
            // Relative paths.
            ("README.md", true),
            ("Cargo.toml", true),
            ("lambo.example.toml", true),
            ("foo.test.ts", true),
            ("src/main.rs", true),
            ("src/mcp/server/tools/scope.rs", true),
            ("./run.sh", true),
            ("../lambo/AGENTS.md", true),
            ("..\\lambo\\AGENTS.md", true),
            (".\\run.ps1", true),
            (".github/workflows/ci.yml", true),
            ("docs/reference/", true),
            ("src\\lib.rs", true),
            (" src/main.rs ", true),
            (".env", true),
            (".gitignore", true),
            ("Makefile", true),
            ("Dockerfile", true),
            ("Justfile", true),
            ("docker/Dockerfile", true),
            ("src/main.rs:42", true),
            ("src/main.rs:42:7", true),
            ("README.md#L10", true),
            ("src/lib.rs#L10-L20", true),
            ("Cargo.toml:3", true),
            // Domains, libraries and remotes.
            ("github.com", false),
            ("crates.io", false),
            ("Node.js", false),
            ("socket.io", false),
            ("vercel/next.js", false),
            ("docs.rs", false),
            ("api.endorlabs.com", false),
            ("github.com/nrynss/lambo/blob/main/README.md", false),
            ("git@github.com:nrynss/lambo.git", false),
            ("https://github.com/nrynss/lambo/blob/main/README.md", false),
            // Absolute paths.
            ("/Users/narayan/Documents/work/lambo/README.md", false),
            ("~/lambo/README.md", false),
            ("C:\\work\\lambo\\README.md", false),
            ("\\\\host\\share\\x.txt", false),
            // Prose, ids, branches and slugs.
            ("and/or", false),
            ("I/O", false),
            ("TCP/IP", false),
            ("50/50", false),
            ("N/A", false),
            ("merged PR #52", false),
            ("edited src/main.rs", false),
            ("feat/33-pr4-write-scope", false),
            ("nrynss/lambo#147", false),
            ("lambo-0.5.0", false),
            ("v0.6.0", false),
            ("e333bc7c", false),
            ("1dc87ca4-4410-4ed2-8777-d8748aa68013", false),
            ("docs/reference", false),
            ("..", false),
            ("...", false),
            (".com", false),
            (".md", false),
            (".NET", false),
            ("..x", false),
            ("src.old/main.rs", false),
            ("v1.2/x.rs", false),
            (".envrc", true),
            (".github/CODEOWNERS", true),
            ("", false),
        ];
        for (entry, path) in table {
            assert_eq!(is_bare_relative_path(entry), *path, "{entry:?}");
        }
    }
}
