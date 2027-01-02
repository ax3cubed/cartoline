//! cs-imports and manifest-cs: `using` directives from C#, on tree-sitter, and the .csproj fields
//! that say a project's root namespace.
//!
//! Specifiers: `using A.B;` and `global using A.B;` give `A.B`; an alias `using X = A.B.C;` gives
//! `A.B.C`; `using static A.B.C;` gives `static:A.B.C`. A `using (…)` statement is not a directive
//! and gives nothing.

use serde_json::json;
use tree_sitter::{Language, Node};

use crate::syntax::{parse, span, text, walk};
use crate::{BlobFacts, Extractor, Fact, ImportStyle, SkipReason};

pub struct CsImports;
pub struct ManifestCs;

const CS: &str = "cs-imports/cs";
const CSPROJ: &str = "manifest-cs/csproj";

fn language(_: &str) -> Language {
    tree_sitter_c_sharp::LANGUAGE.into()
}

/// A directive's target: keywords, alias, `;` and whitespace dropped; `None` for one with a
/// comment inside (rare) or a `global::` prefix, which is kept off.
fn target(n: Node, src: &[u8]) -> Option<(bool, String)> {
    let t = text(n, src);
    if t.contains('/') {
        return None;
    }
    let mut w: Vec<&str> = t.trim_end_matches(';').split_whitespace().collect();
    w.retain(|x| !matches!(*x, "global" | "using" | "unsafe"));
    let st = w.first() == Some(&"static");
    if st {
        w.remove(0);
    }
    let joined = w.concat();
    let name = joined.rsplit_once('=').map_or(joined.as_str(), |(_, r)| r);
    let name = name.strip_prefix("global::").unwrap_or(name);
    // `List<int>` in an alias: the type's name only.
    let name = name.split('<').next().unwrap_or(name);
    (!name.is_empty()).then(|| (st, name.to_owned()))
}

fn visit(n: Node, src: &[u8], out: &mut Vec<Fact>) {
    if n.kind() != "using_directive" {
        return;
    }
    if let Some((st, name)) = target(n, src) {
        out.push(Fact::Import {
            spec: if st { format!("static:{name}") } else { name },
            style: ImportStyle::CsUsing,
            span: span(n),
        });
    }
}

impl Extractor for CsImports {
    fn name(&self) -> &'static str {
        "cs-imports"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn kinds(&self) -> &'static [&'static str] {
        &[CS]
    }
    fn handles(&self, path: &str) -> Option<&'static str> {
        path.ends_with(".cs").then_some(CS)
    }
    fn extract(&self, kind: &'static str, bytes: &[u8]) -> BlobFacts {
        if let Some(r) = crate::skip_reason(bytes) {
            return BlobFacts::Skipped(r);
        }
        let Some(tree) = parse(kind, language, bytes) else {
            return BlobFacts::Skipped(SkipReason::Timeout);
        };
        let mut facts = Vec::new();
        walk(&tree, |n| visit(n, bytes, &mut facts));
        facts.sort();
        facts.dedup();
        BlobFacts::Facts(facts)
    }
}

/// The text of the first `<tag>…</tag>`.
fn element<'a>(t: &'a str, tag: &str) -> Option<&'a str> {
    let start = t.find(&format!("<{tag}>"))? + tag.len() + 2;
    let len = t[start..].find(&format!("</{tag}>"))?;
    Some(t[start..start + len].trim()).filter(|v| !v.is_empty() && !v.contains(['$', '<']))
}

impl Extractor for ManifestCs {
    fn name(&self) -> &'static str {
        "manifest-cs"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn kinds(&self) -> &'static [&'static str] {
        &[CSPROJ]
    }
    fn handles(&self, path: &str) -> Option<&'static str> {
        path.ends_with(".csproj").then_some(CSPROJ)
    }
    /// `root_namespace`: `<RootNamespace>`, else `<AssemblyName>`; the resolver falls back to the
    /// file's name. Read as text (ponytail: one tag lookup, not an XML parser; a value set from an
    /// MSBuild property such as `$(X)` is dropped).
    fn extract(&self, _kind: &'static str, bytes: &[u8]) -> BlobFacts {
        if let Some(r) = crate::skip_reason(bytes) {
            return BlobFacts::Skipped(r);
        }
        let t = String::from_utf8_lossy(bytes);
        let ns = element(&t, "RootNamespace").or_else(|| element(&t, "AssemblyName"));
        BlobFacts::Facts(
            ns.map(|ns| Fact::Manifest {
                field: "root_namespace".into(),
                value: json!(ns).to_string(),
            })
            .into_iter()
            .collect(),
        )
    }
}
