//! rs-imports and manifest-rs: import facts from Rust, on tree-sitter, and the Cargo.toml fields
//! resolution reads. Only what is written is a fact; a macro that expands to a `use` or `mod` is
//! never expanded.
//!
//! Specifiers:
//! - `use a::b::c;` gives `a::b::c`; a use tree gives one per leaf (`a::{b, c::d, self}` gives
//!   `a::b`, `a::c::d` and `a`); a glob `a::*` and an alias `a as x` give `a`. Inside an inline
//!   `mod x { … }`, each `super` that only leaves the inline module is dropped, so the common
//!   `mod tests { use super::*; }` names the file's own module (`self`).
//! - `extern crate foo;` gives `foo`.
//! - `mod foo;` at the top of a file gives `mod:foo`; with `#[path = "x.rs"]` it gives `path:x.rs`.

use serde_json::{Value, json};
use tree_sitter::{Language, Node};

use crate::syntax::{parse, span, text, walk};
use crate::{BlobFacts, Extractor, Fact, ImportStyle, SkipReason};

pub struct RsImports;
pub struct ManifestRs;

const RS: &str = "rs-imports/rs";
const CARGO: &str = "manifest-rs/cargo";

fn language(_: &str) -> Language {
    tree_sitter_rust::LANGUAGE.into()
}

impl Extractor for RsImports {
    fn name(&self) -> &'static str {
        "rs-imports"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn kinds(&self) -> &'static [&'static str] {
        &[RS]
    }
    fn handles(&self, path: &str) -> Option<&'static str> {
        path.ends_with(".rs").then_some(RS)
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

fn push(out: &mut Vec<Fact>, n: Node, spec: String, style: ImportStyle) {
    // `$x` paths are macro_rules metavariables: nothing to resolve.
    if !spec.is_empty() && !spec.contains('$') {
        out.push(Fact::Import {
            spec,
            style,
            span: span(n),
        });
    }
}

/// A path as written, without whitespace or a leading `::`.
fn path(n: Node, src: &[u8]) -> String {
    let t: String = text(n, src)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    t.trim_start_matches("::").to_owned()
}

fn joined(prefix: &str, leaf: &str) -> String {
    match (prefix.is_empty(), leaf) {
        (true, _) => leaf.to_owned(),
        (false, "self" | "") => prefix.to_owned(),
        (false, _) => format!("{prefix}::{leaf}"),
    }
}

/// The leaves of a use tree under `prefix`.
fn use_tree(n: Node, src: &[u8], prefix: &str, out: &mut Vec<String>) {
    match n.kind() {
        "scoped_use_list" => {
            let p = n
                .child_by_field_name("path")
                .map(|p| path(p, src))
                .unwrap_or_default();
            if let Some(list) = n.child_by_field_name("list") {
                use_tree(list, src, &joined(prefix, &p), out);
            }
        }
        "use_list" => {
            let mut c = n.walk();
            for child in n.named_children(&mut c) {
                use_tree(child, src, prefix, out);
            }
        }
        "use_as_clause" => {
            if let Some(p) = n.child_by_field_name("path") {
                out.push(joined(prefix, &path(p, src)));
            }
        }
        "use_wildcard" => {
            let p = path(n, src);
            out.push(joined(
                prefix,
                p.trim_end_matches('*').trim_end_matches("::"),
            ));
        }
        "identifier" | "scoped_identifier" | "crate" | "self" | "super" => {
            out.push(joined(prefix, &path(n, src)));
        }
        _ => {}
    }
}

/// How many inline `mod x { … }` blocks hold `n`.
fn inline_depth(n: Node) -> usize {
    let mut d = 0;
    let mut p = n.parent();
    while let Some(x) = p {
        if x.kind() == "mod_item" {
            d += 1;
        }
        p = x.parent();
    }
    d
}

/// Drops the `super`s that only leave inline modules; the file's own module is `self`.
fn out_of_inline(spec: String, depth: usize) -> String {
    if depth == 0 {
        return spec;
    }
    let segs: Vec<&str> = spec.split("::").collect();
    let supers = segs.iter().take_while(|s| **s == "super").count();
    if supers == 0 {
        // `self::x` in an inline module names that module; its file is the nearest answer.
        return if segs[0] == "self" {
            "self".into()
        } else {
            spec
        };
    }
    let drop = supers.min(depth);
    let rest = &segs[drop..];
    if drop == supers {
        let mut v = vec!["self"];
        v.extend(rest);
        v.join("::")
    } else {
        rest.join("::")
    }
}

/// `#[path = "x"]` among the attributes just before `n`.
fn path_attr(n: Node, src: &[u8]) -> Option<String> {
    let mut p = n.prev_named_sibling();
    while let Some(a) = p.filter(|a| a.kind() == "attribute_item") {
        let t: String = text(a, src)
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if let Some(v) = t
            .strip_prefix("#[path=\"")
            .and_then(|v| v.strip_suffix("\"]"))
        {
            return Some(v.to_owned());
        }
        p = a.prev_named_sibling();
    }
    None
}

fn visit(n: Node, src: &[u8], out: &mut Vec<Fact>) {
    match n.kind() {
        "use_declaration" => {
            let Some(arg) = n.child_by_field_name("argument") else {
                return;
            };
            let mut leaves = Vec::new();
            use_tree(arg, src, "", &mut leaves);
            let depth = inline_depth(n);
            for l in leaves {
                push(out, n, out_of_inline(l, depth), ImportStyle::RustUse);
            }
        }
        "extern_crate_declaration" => {
            if let Some(name) = n.child_by_field_name("name") {
                let t = text(name, src);
                if t != "self" {
                    push(out, n, t.to_owned(), ImportStyle::RustUse);
                }
            }
        }
        // Only file modules at the top: an inline module's `mod x;` sits in a folder of its own.
        "mod_item"
            if n.child_by_field_name("body").is_none()
                && n.parent().is_some_and(|p| p.kind() == "source_file") =>
        {
            let spec = match path_attr(n, src) {
                Some(p) => format!("path:{p}"),
                None => match n.child_by_field_name("name") {
                    Some(name) => format!("mod:{}", text(name, src)),
                    None => return,
                },
            };
            push(out, n, spec, ImportStyle::RustMod);
        }
        _ => {}
    }
}

impl Extractor for ManifestRs {
    fn name(&self) -> &'static str {
        "manifest-rs"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn kinds(&self) -> &'static [&'static str] {
        &[CARGO]
    }
    fn handles(&self, path: &str) -> Option<&'static str> {
        (path.rsplit('/').next() == Some("Cargo.toml")).then_some(CARGO)
    }
    fn extract(&self, _kind: &'static str, bytes: &[u8]) -> BlobFacts {
        if let Some(r) = crate::skip_reason(bytes) {
            return BlobFacts::Skipped(r);
        }
        let Some(v) = std::str::from_utf8(bytes)
            .ok()
            .and_then(|t| t.parse::<toml::Table>().ok())
        else {
            return BlobFacts::Facts(vec![]);
        };
        let s = |a: &str, b: &str| -> Value {
            v.get(a)
                .and_then(|x| x.get(b))
                .and_then(|x| x.as_str())
                .map_or(Value::Null, |x| json!(x))
        };
        // A virtual manifest (workspace only) has no package: no facts, no crate.
        let mut f: Vec<Fact> = [
            ("name", s("package", "name")),
            ("lib_name", s("lib", "name")),
            ("lib_path", s("lib", "path")),
        ]
        .into_iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| Fact::Manifest {
            field: k.to_owned(),
            value: v.to_string(),
        })
        .collect();
        f.sort();
        BlobFacts::Facts(f)
    }
}
