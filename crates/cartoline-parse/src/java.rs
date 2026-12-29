//! java-imports and manifest-java: import facts from Java, on tree-sitter, and the build files
//! that mark a Maven or Gradle module.
//!
//! Each spec carries the file's own package, so the resolver can find the file's source root from
//! its path whatever the layout: `pkg:import`. `package com.acme.app; import com.acme.util.Strings;`
//! gives `com.acme.app:com.acme.util.Strings`; `import com.acme.util.*;` gives
//! `com.acme.app:com.acme.util.*`; `import static a.B.m;` gives `pkg:a.B.m` with the static style.
//! A file with no package declaration has an empty package (`:a.B`).

use tree_sitter::{Language, Node};

use crate::syntax::{parse, span, text};
use crate::{BlobFacts, Extractor, Fact, ImportStyle, SkipReason};

pub struct JavaImports;
pub struct ManifestJava;

const JAVA: &str = "java-imports/java";
const POM: &str = "manifest-java/pom";
const GRADLE: &str = "manifest-java/gradle";

fn language(_: &str) -> Language {
    tree_sitter_java::LANGUAGE.into()
}

/// A declaration's text without its keywords, `;` and whitespace: `static a.b.*` style.
fn words(n: Node, src: &[u8], keyword: &str) -> String {
    let t = text(n, src).trim().trim_end_matches(';');
    let t = t.strip_prefix(keyword).unwrap_or(t);
    // Comments inside a declaration are rare; a `/` means one, and the declaration is skipped.
    if t.contains('/') {
        return String::new();
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Extractor for JavaImports {
    fn name(&self) -> &'static str {
        "java-imports"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn kinds(&self) -> &'static [&'static str] {
        &[JAVA]
    }
    fn handles(&self, path: &str) -> Option<&'static str> {
        path.ends_with(".java").then_some(JAVA)
    }
    fn extract(&self, kind: &'static str, bytes: &[u8]) -> BlobFacts {
        if let Some(r) = crate::skip_reason(bytes) {
            return BlobFacts::Skipped(r);
        }
        let Some(tree) = parse(kind, language, bytes) else {
            return BlobFacts::Skipped(SkipReason::Timeout);
        };
        let mut pkg = String::new();
        let mut imports = Vec::new();
        // Both sit at the top of the file: no need to walk below the root's children.
        let root = tree.root_node();
        let mut c = root.walk();
        for n in root.named_children(&mut c) {
            match n.kind() {
                "package_declaration" => pkg = words(n, bytes, "package").replace(' ', ""),
                "import_declaration" => imports.push(n),
                _ => {}
            }
        }
        let mut facts: Vec<Fact> = imports
            .into_iter()
            .filter_map(|n| {
                let w = words(n, bytes, "import");
                let (style, name) = match w.strip_prefix("static ") {
                    Some(rest) => (ImportStyle::JavaStatic, rest.replace(' ', "")),
                    None => (ImportStyle::Java, w.replace(' ', "")),
                };
                (!name.is_empty()).then(|| Fact::Import {
                    spec: format!("{pkg}:{name}"),
                    style,
                    span: span(n),
                })
            })
            .collect();
        facts.sort();
        facts.dedup();
        BlobFacts::Facts(facts)
    }
}

impl Extractor for ManifestJava {
    fn name(&self) -> &'static str {
        "manifest-java"
    }
    fn version(&self) -> &'static str {
        "1.0.0"
    }
    fn kinds(&self) -> &'static [&'static str] {
        &[POM, GRADLE]
    }
    fn handles(&self, path: &str) -> Option<&'static str> {
        match path.rsplit('/').next() {
            Some("pom.xml") => Some(POM),
            Some("build.gradle" | "build.gradle.kts") => Some(GRADLE),
            _ => None,
        }
    }
    /// No fields: a build file says where a module is, and its `src/main/java` and
    /// `src/test/java` are the roots (ponytail: a custom `sourceDirectory` isn't read).
    fn extract(&self, _kind: &'static str, bytes: &[u8]) -> BlobFacts {
        crate::skip_reason(bytes).map_or(BlobFacts::Facts(vec![]), BlobFacts::Skipped)
    }
}
