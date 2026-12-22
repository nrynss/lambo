//! `lambo_inspect`: the bounded neighbourhood around a resolved focus.

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::json;

use crate::canon::{explain_node, render_admission, EvalParams};
use crate::mcp::server::params::{check_size, InspectParams};
use crate::mcp::server::response::{attach_warnings, bad_param};
use crate::mcp::server::trace::{focus_for_ledger, note_facts};
use crate::mcp::server::LamboServer;
use crate::memory::Memory;

use super::scope::Scoped;

const TOOL: &str = "lambo_inspect";
use crate::surface::focus::{
    ambiguous_refusal, fuzzy_note, missing_refusal, oversized_refusal, resolve_focus, Focus,
    FocusKind,
};
use crate::surface::limits::MAX_INSPECT_DEPTH;
use crate::surface::neighbourhood::{contradiction_line, render_neighbourhood_parts};
use crate::surface::validate::{check_in_range, require_nonempty};

impl LamboServer {
    pub(in crate::mcp::server) async fn inspect_impl(&self, p: InspectParams) -> CallToolResult {
        if let Err(e) = self.check_agent_id(&p.agent_id) {
            return e;
        }
        let mut warnings: Vec<String> = Vec::new();
        if let Err(e) = require_nonempty("focus", &p.focus) {
            return bad_param(e);
        }
        if let Err(e) = check_size("focus", &p.focus) {
            return e;
        }
        let depth = p.depth.unwrap_or(2);
        if let Err(e) = check_in_range("depth", depth, 0, MAX_INSPECT_DEPTH) {
            return bad_param(e);
        }
        // #33 PR 3 review M1: `scope` reads a layer's concept, as a recall
        // hit from that layer names it. Resolved as `lambo_recall` resolves
        // it; the layer is looked up last, just before the read.
        let layer = match p.scope.as_deref().map(|s| self.resolve_scope(TOOL, s)) {
            None | Some(Ok(Scoped::Own)) => None,
            Some(Ok(Scoped::Layer(handle))) => match self.read_layer(
                TOOL,
                handle,
                &format!("inspect without scope to read {}", self.mem.session()),
            ) {
                Ok(live) => Some(live),
                Err(e) => return e,
            },
            Some(Err(e)) => return e,
        };
        let mem: &Memory = layer.as_ref().map_or(&self.mem, |l| &l.mem);
        let scope = p.scope.clone();

        // Retired alias ids remain inspectable, but never silently redirect a
        // caller's focus or expose archived embedding vectors.
        let retired_id = uuid::Uuid::parse_str(p.focus.trim())
            .ok()
            .map(crate::types::NodeId)
            .or_else(|| {
                let focus = p.focus.trim();
                if !crate::surface::resolve::is_short_id_shaped(focus) {
                    return None;
                }
                let graph = mem.graph().read();
                let mut matches = graph.retired_aliases().filter(|a| {
                    a.concept
                        .id
                        .0
                        .simple()
                        .to_string()
                        .starts_with(&focus.to_ascii_lowercase())
                });
                let first = matches.next()?.concept.id;
                matches.next().is_none().then_some(first)
            });
        if let Some(id) = retired_id
            && let Some(retired) = mem.graph().read().retired_alias(id)
        {
            let text = format!(
                "retired alias {}: {}\nreplacement: {}\nretired at: {}\narchived incident edges: {}\nThis identity is historical; use the replacement id for new writes.",
                retired.concept.id, retired.concept.content, retired.target,
                retired.retired_at, retired.edges.len(),
            );
            let mut out = CallToolResult::success(vec![ContentBlock::text(text.clone())]);
            out.structured_content = Some(json!({
                "view": text,
                "retired_alias": {
                    "id": retired.concept.id,
                    "content": retired.concept.content,
                    "concept_type": retired.concept.concept_type,
                    "original_status": retired.concept.canonization_status,
                    "replacement": retired.target,
                    "retired_at": retired.retired_at,
                    "archived_edge_count": retired.edges.len(),
                },
                "scope": scope,
                "warnings": [],
            }));
            return out;
        }

        // One short read section, no `.await` inside (spec §6.4).
        let now = crate::time::Timestamp::now();
        let min_age = mem.config().canonization_edge_min_age;
        let focus = p.focus.trim();
        let resolved = {
            let g = mem.graph().read();
            let matched = match resolve_focus(&g, focus) {
                Focus::Exact { id, kind } => Ok((id, kind, None)),
                Focus::Fuzzy {
                    id,
                    content,
                    bounded,
                } => {
                    // A fuzzy resolution is stated in the *text*, not only in a
                    // warning: "focus: <something the caller did not ask for>"
                    // is exactly the line a model reads straight past. A
                    // bounded one also names the bound (issue #9), so the
                    // caller knows what was not scanned.
                    let note = fuzzy_note(focus, &content, bounded.as_ref());
                    Ok((id, FocusKind::Fuzzy, Some(note)))
                }
                other => Err(other),
            };
            matched.map(|(id, kind, note)| {
                (
                    id,
                    kind,
                    note,
                    render_neighbourhood_parts(&g, id, depth),
                    contradiction_line(&g, id, min_age, now),
                )
            })
        };

        let (focus_id, kind, note, view, contradicted) = match resolved {
            Ok(v) => v,
            Err(Focus::Ambiguous {
                candidates,
                bounded,
            }) => {
                // Refuse rather than pick (R1/T82-7): an arbitrary pick fed a
                // node_id the caller never named into `lambo_reserve` and into
                // edits, and the pick changed between calls.
                let msg = format!(
                    "lambo_inspect: {}",
                    ambiguous_refusal(p.focus.trim(), &candidates, bounded.as_ref())
                );
                // Issue #9: every inspect failure names its mode and its focus
                // in the ledger facts BEFORE the error returns, so telemetry
                // can classify the refusal without reprobing.
                note_facts(|| {
                    json!({
                        "failure": "ambiguous",
                        "focus": focus_for_ledger(&p.focus),
                    })
                });
                return CallToolResult::error(vec![ContentBlock::text(msg)]);
            }
            Err(Focus::Oversized { cap, near }) => {
                // T8.7 residual #3 graph-size guard, relaxed by issue #9: the
                // O(total-content) pass is still refused, but the bounded
                // subset was scanned and matched nothing. The refusal says so
                // and names the bound, because the concept the caller meant
                // may exist outside the subset; exact / node-id focus still
                // works. The near-match remediation survives past the cap,
                // ranked within the subset only and announced as such.
                note_facts(|| {
                    json!({
                        "failure": "oversized",
                        "focus": focus_for_ledger(&p.focus),
                    })
                });
                let msg = format!("lambo_inspect: {}", oversized_refusal(cap, &near));
                return CallToolResult::error(vec![ContentBlock::text(msg)]);
            }
            Err(Focus::Missing { near }) => {
                // Issue #9: the bare "no concept matching" refusal is how 22
                // of 78 dogfood-rig inspects failed. Do what Ambiguous does:
                // refuse, explain, and offer the closest concepts with their
                // node ids, announced as suggestions.
                let msg = format!(
                    "lambo_inspect: {}",
                    missing_refusal(&p.focus, &mem.session().0, &near)
                );
                note_facts(|| {
                    json!({
                        "failure": "missing",
                        "focus": focus_for_ledger(&p.focus),
                    })
                });
                return CallToolResult::error(vec![ContentBlock::text(msg)]);
            }
            // Unreachable: Exact and Fuzzy are resolved in the read section
            // above, and `Focus` has no further variants.
            Err(Focus::Exact { .. } | Focus::Fuzzy { .. }) => {
                unreachable!("Exact and Fuzzy resolve in the read section")
            }
        };

        // #36 PR 3: why the focus is or is not admitted to its next status,
        // through the evaluator's own predicates and the live config. A store
        // fault degrades this additive section to a warning; the
        // neighbourhood still answers. A scoped call explains the layer's
        // concept against the layer's own graph, store and config (#33).
        let params = EvalParams::from_config(mem.config());
        let admission = match explain_node(
            mem.graph(),
            mem.store().as_ref(),
            focus_id,
            &params,
            crate::time::Timestamp::now(),
        )
        .await
        {
            Ok(a) => a,
            Err(e) => {
                warnings.push(format!("canonization explanation unavailable: {e}"));
                None
            }
        };
        let section = crate::canon::with_last_demotion(
            admission.as_ref().map(render_admission),
            &mem.graph().read(),
            focus_id,
        );
        let text = view.text(section.as_deref());
        let mut structured = view.json;
        structured["resolution"] = json!({ "kind": kind, "value": focus });

        // A fuzzy resolution is stated in the *text*, not only in a warning:
        // "focus: <something the caller did not ask for>" is exactly the line a
        // model reads straight past.
        let text = match &note {
            Some(n) => {
                warnings.push(n.clone());
                format!("{n}\n{text}")
            }
            None => text,
        };

        // #226: a contradicted focus warns, by the same ruling recall
        // renders — an incoming Contradicts edge must not read as
        // `warnings: []`.
        let contradicted_hit = contradicted.is_some();
        if let Some(line) = contradicted {
            warnings.push(line);
        }

        // I1: enough to place an inspect in a call sequence without carrying the
        // whole neighbourhood into the ledger. `fuzzy` is worth a field — a
        // resolution the caller did not ask for is exactly the friction
        // DOGFOOD metric 6 is looking for. `warnings`/`contradicted` let the
        // same telemetry count warned inspects without re-reading the graph.
        note_facts(|| {
            let mut facts = json!({
                "depth": depth,
                "fuzzy": note.is_some(),
                "warnings": warnings.len(),
                "contradicted": contradicted_hit,
            });
            // #33: additive, only when the caller sent a scope.
            if let Some(scope) = &scope
                && let Some(map) = facts.as_object_mut()
            {
                map.insert("scope".into(), json!(scope));
            }
            facts
        });

        // Issue #30: an inspect that resolved returned its focus concept to the
        // caller — an access. The focus only: the neighbourhood is context
        // around what was asked for (depth up to 5 can reach hundreds of
        // concepts), and a refusal (ambiguous / missing / oversized) returned
        // no concept at all.
        mem.note_accesses([focus_id]);

        let mut out = CallToolResult::success(vec![ContentBlock::text(text.clone())]);
        attach_warnings(&mut out, &warnings);
        out.structured_content = Some(json!({
            "view": text,
            "focus": structured,
            "admission": admission,
            "resolution": note, // Legacy human-readable fuzzy note.
            "warnings": warnings,
        }));
        out
    }
}
