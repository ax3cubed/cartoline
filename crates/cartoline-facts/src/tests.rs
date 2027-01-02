use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use cartoline_parse::{BlobFacts, extractor_for};
use proptest::prelude::*;

use crate::replay::{Change, Interval, Link, LinkKind, Replay, from_scratch};

fn facts(path: &str, src: &str) -> Arc<BlobFacts> {
    let (e, k) = extractor_for(path).expect("tracked");
    Arc::new(e.extract(k, src.as_bytes()))
}

fn put(path: &str, src: &str) -> Change {
    (path.to_owned(), Some(facts(path, src)))
}

fn del(path: &str) -> Change {
    (path.to_owned(), None)
}

fn imp(from: &str, to: &str) -> Link {
    (LinkKind::Import, from.into(), to.into())
}

fn links_of(changes: &[Change]) -> BTreeSet<Link> {
    let mut r = Replay::default();
    r.apply(changes, 0);
    assert_eq!(
        r.links(),
        from_scratch(r.tree()),
        "replay equals from scratch"
    );
    r.links()
}

fn one_link(changes: &[Change], from: &str) -> Option<Link> {
    let l: Vec<Link> = links_of(changes)
        .into_iter()
        .filter(|l| l.1 == from)
        .collect();
    assert!(l.len() <= 1, "{l:?}");
    l.into_iter().next()
}

#[test]
fn relative_paths_extensions_and_index_files() {
    let base = [
        put("src/b/index.ts", ""),
        put("src/c.tsx", ""),
        put("src/d.ts", ""),
    ];
    let with = |src: &str| {
        let mut c = base.to_vec();
        c.push(put("src/a.ts", src));
        one_link(&c, "src/a.ts").map(|l| l.2)
    };
    assert_eq!(with("import './b'"), Some("src/b/index.ts".into()));
    assert_eq!(with("import './c'"), Some("src/c.tsx".into()));
    assert_eq!(
        with("import './d.js'"),
        Some("src/d.ts".into()),
        "the TS ESM rule"
    );
    assert_eq!(with("import '../src/d'"), Some("src/d.ts".into()));
    assert_eq!(with("import './missing'"), None);
}

#[test]
fn tsconfig_paths_through_extends() {
    let c = [
        put(
            "tsconfig.base.json",
            r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
        ),
        put(
            "tsconfig.json",
            r#"{"extends":"./tsconfig.base.json","compilerOptions":{"strict":true}}"#,
        ),
        put("src/util.ts", ""),
        put("app/main.ts", "import { u } from '@/util';"),
    ];
    assert_eq!(
        one_link(&c, "app/main.ts"),
        Some(imp("app/main.ts", "src/util.ts"))
    );
}

#[test]
fn workspace_packages_exports_and_package_links() {
    let mut c = vec![
        put(
            "pkg/package.json",
            r#"{"name":"@s/pkg","exports":{".":"./src/index.ts","./util":"./src/util.ts"}}"#,
        ),
        put("pkg/src/index.ts", ""),
        put("pkg/src/util.ts", ""),
        put(
            "old/package.json",
            r#"{"name":"old","main":"dist/index.js"}"#,
        ),
        put("app/a.ts", "import '@s/pkg';"),
    ];
    assert_eq!(
        one_link(&c, "app/a.ts"),
        Some(imp("app/a.ts", "pkg/src/index.ts"))
    );
    c.push(put("app/b.ts", "import '@s/pkg/util';"));
    assert_eq!(
        one_link(&c, "app/b.ts"),
        Some(imp("app/b.ts", "pkg/src/util.ts"))
    );
    // Its entry point is a build output that isn't in git: a link to the package itself.
    c.push(put("app/c.ts", "import 'old';"));
    assert_eq!(
        one_link(&c, "app/c.ts"),
        Some((
            LinkKind::Package,
            "app/c.ts".into(),
            "old/package.json".into()
        ))
    );
    // npm dependencies and built-ins are not links.
    c.push(put(
        "app/d.ts",
        "import 'react'; import 'fs'; import 'node:path';",
    ));
    assert_eq!(one_link(&c, "app/d.ts"), None);
}

#[test]
fn exports_conditions_match_in_file_order() {
    let with = |exports: &str| {
        let c = [
            put(
                "p/package.json",
                &format!(r#"{{"name":"p","exports":{{".":{exports}}}}}"#),
            ),
            put("p/a.ts", ""),
            put("p/b.ts", ""),
            put("x.ts", "import 'p';"),
        ];
        one_link(&c, "x.ts").map(|l| l.2)
    };
    assert_eq!(
        with(r#"{"import":"./a.ts","default":"./b.ts"}"#),
        Some("p/a.ts".into())
    );
    assert_eq!(
        with(r#"{"default":"./b.ts","import":"./a.ts"}"#),
        Some("p/b.ts".into())
    );
}

#[test]
fn config_cannot_reach_outside_the_tree() {
    let c = [
        put(
            "tsconfig.json",
            r#"{"extends":"../../../../etc/x","compilerOptions":{"baseUrl":"/","paths":{"*":["../../../etc/*"]}}}"#,
        ),
        put(
            "pkg/package.json",
            r#"{"name":"../../etc","main":"/etc/passwd"}"#,
        ),
        put(
            "a.ts",
            "import '../../../../etc/passwd'; import 'passwd'; import '../../etc';",
        ),
    ];
    assert_eq!(one_link(&c, "a.ts"), None);
}

/// bench.mjs's self-check history, ported.
#[test]
fn research_self_check_history() {
    let mut r = Replay::default();
    r.apply(
        &[put("src/a.ts", "import a from './b'; import l from 'lib';")],
        0,
    );
    assert!(r.links().is_empty(), "b and lib don't exist yet");
    r.apply(
        &[
            put("src/b/index.ts", ""),
            put("lib/package.json", r#"{"name":"lib"}"#),
        ],
        1,
    );
    r.apply(&[put("src/b.ts", "")], 2); // a better candidate appears: the link moves
    r.apply(
        &[
            put("lib/package.json", r#"{"name":"other"}"#),
            put("src/a.ts", "import a from './b';"),
        ],
        3,
    );
    let mut closed = r.closed.clone();
    closed.sort();
    assert_eq!(
        closed,
        vec![
            Interval {
                link: imp("src/a.ts", "src/b/index.ts"),
                from: 1,
                to: 2
            },
            Interval {
                link: (
                    LinkKind::Package,
                    "src/a.ts".into(),
                    "lib/package.json".into()
                ),
                from: 1,
                to: 3
            },
        ]
    );
    assert_eq!(
        r.open().map(|(l, s)| (l.clone(), s)).collect::<Vec<_>>(),
        vec![(imp("src/a.ts", "src/b.ts"), 2)]
    );
    assert_eq!(r.links(), from_scratch(r.tree()));
}

#[test]
fn a_link_that_closes_and_reopens_in_one_step_stays_open() {
    let mut r = Replay::default();
    r.apply(&[put("b.ts", ""), put("a.ts", "import './b';")], 0);
    r.apply(
        &[put("a.ts", "import './b.js';"), put("b.ts", "export {}")],
        1,
    );
    assert!(r.closed.is_empty());
    assert_eq!(r.open().count(), 1);
}

#[test]
fn version_bumps_re_resolve_nothing() {
    let mut r = Replay::default();
    r.apply(
        &[
            put(
                "p/package.json",
                r#"{"name":"p","version":"1.0.0","exports":"./i.ts"}"#,
            ),
            put("p/i.ts", ""),
            put("a.ts", "import 'p';"),
        ],
        0,
    );
    let before = r.stats.resolutions;
    r.apply(
        &[put(
            "p/package.json",
            r#"{"name":"p","version":"1.0.1","exports":"./i.ts"}"#,
        )],
        1,
    );
    assert_eq!(r.stats.resolutions, before);
    r.apply(
        &[
            put("p/package.json", r#"{"name":"p","exports":"./j.ts"}"#),
            put("p/j.ts", ""),
        ],
        2,
    );
    assert_eq!(r.links(), BTreeSet::from([imp("a.ts", "p/j.ts")]));
}

// The first HD-06 property: replay equals direct indexing on generated histories.

const SOURCES: [&str; 8] = [
    "src/a.ts",
    "src/b.ts",
    "src/b/index.ts",
    "src/c.tsx",
    "lib/x.js",
    "pkg/src/index.ts",
    "pkg/src/util.ts",
    "app/main.ts",
];
const SPECS: [&str; 14] = [
    "./b",
    "./b.js",
    "../lib/x",
    "./c",
    "@/b",
    "@/c",
    "pkg",
    "pkg/util",
    "pkg2",
    "react",
    "fs",
    "../pkg/src/util",
    "./index",
    "../src/b",
];
const MANIFESTS: [&str; 5] = [
    "pkg/package.json",
    "pkg2/package.json",
    "tsconfig.json",
    "tsconfig.base.json",
    // A nearer tsconfig that comes and goes, and whose `extends` may not be there.
    "pkg/tsconfig.json",
];

fn manifest(path: &str, v: u8) -> String {
    let v = v as usize;
    if path.ends_with("package.json") {
        let name = ["pkg", "pkg2", "other"][v % 3];
        let exports = [
            "",
            r#","exports":{".":"./src/index.ts"}"#,
            r#","exports":{".":"./src/index.ts","./util":"./src/util.ts"}"#,
        ][(v / 3) % 3];
        let main = ["", r#","main":"dist/index.js""#][(v / 9) % 2];
        format!(r#"{{"name":"{name}","version":"1.{v}.0"{exports}{main}}}"#)
    } else {
        let extends = ["", r#""extends":"./tsconfig.base.json","#][v % 2];
        let opts = [
            r#"{"strict":true}"#,
            r#"{"baseUrl":"."}"#,
            r#"{"baseUrl":".","paths":{"@/*":["src/*"]}}"#,
            r#"{"paths":{"@/*":["./src/b/*"]}}"#,
            r#"{"allowJs":true},"exclude":["src/b.ts"]"#,
            r#"{"baseUrl":"."},"include":["src/*.ts","app"]"#,
        ][(v / 2) % 6];
        format!(r#"{{{extends}"compilerOptions":{opts}}}"#)
    }
}

#[derive(Debug, Clone)]
enum Op {
    Source(u8, u16),
    Manifest(u8, u8),
    Delete(u8),
}

fn change(op: &Op) -> Change {
    match op {
        Op::Source(f, mask) => {
            let path = SOURCES[*f as usize % SOURCES.len()];
            let src: String = SPECS
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(i, s)| format!("import x{i} from '{s}';\n"))
                .collect();
            put(path, &src)
        }
        Op::Manifest(f, v) => {
            let path = MANIFESTS[*f as usize % MANIFESTS.len()];
            put(path, &manifest(path, *v))
        }
        Op::Delete(f) => {
            let all: Vec<&str> = SOURCES.iter().chain(&MANIFESTS).copied().collect();
            del(all[*f as usize % all.len()])
        }
    }
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        5 => (any::<u8>(), any::<u16>()).prop_map(|(f, m)| Op::Source(f, m)),
        3 => (any::<u8>(), any::<u8>()).prop_map(|(f, v)| Op::Manifest(f, v)),
        2 => any::<u8>().prop_map(Op::Delete),
    ]
}

/// Every interval written, with open ones running to the end.
fn all_intervals(r: &Replay, end: u64) -> Vec<Interval> {
    let mut v = r.closed.clone();
    v.extend(r.open().map(|(l, s)| Interval {
        link: l.clone(),
        from: s,
        to: end,
    }));
    v.sort();
    v
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]
    #[test]
    fn replay_equals_direct_indexing(steps in proptest::collection::vec(proptest::collection::vec(op(), 1..4), 1..30)) {
        let mut r = Replay::default();
        let mut ablation = Replay::new(false);
        let mut at_step = Vec::new();
        for (seq, ops) in steps.iter().enumerate() {
            // One change per path per step, as a tree diff gives.
            let mut by_path: HashMap<String, Change> = HashMap::new();
            for o in ops {
                let c = change(o);
                by_path.insert(c.0.clone(), c);
            }
            let changes: Vec<Change> = by_path.into_values().collect();
            r.apply(&changes, seq as u64);
            ablation.apply(&changes, seq as u64);
            prop_assert_eq!(r.links(), from_scratch(r.tree()), "step {}", seq);
            at_step.push(r.links());
        }
        let end = steps.len() as u64;
        let all = all_intervals(&r, end);
        for (s, want) in at_step.iter().enumerate() {
            let s = s as u64;
            let got: BTreeSet<Link> = all.iter().filter(|i| i.from <= s && s < i.to).map(|i| i.link.clone()).collect();
            prop_assert_eq!(&got, want, "intervals reproduce the link set at step {}", s);
        }
        prop_assert_eq!(all, all_intervals(&ablation, end), "the reverse index changes nothing");
        prop_assert!(r.stats.resolutions <= ablation.stats.resolutions);
    }
}

/// The tree as changes, for a restore.
fn tree_changes(r: &Replay) -> Vec<Change> {
    r.tree()
        .iter()
        .map(|(p, f)| (p.clone(), Some(Arc::clone(f))))
        .collect()
}

#[test]
fn a_snapshot_that_does_not_match_the_tree_is_refused() {
    let mut r = Replay::default();
    r.apply(&[put("src/a.ts", "import './b'"), put("src/b.ts", "")], 0);
    let snap = r.snapshot();
    let mut tree = tree_changes(&r);
    assert!(Replay::restore(&tree, 0, &snap).is_some());
    tree.push(put("src/c.ts", "import './a'"));
    assert!(
        Replay::restore(&tree, 0, &snap).is_none(),
        "a reference it lacks"
    );
    assert!(Replay::restore(&tree_changes(&r), 0, b"garbage").is_none());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]
    /// A replay restored from a snapshot at any step continues exactly as the one that never
    /// stopped: same links, intervals closing at the same steps, no resolution at restore.
    #[test]
    fn restore_continues_like_the_replay_that_never_stopped(
        steps in proptest::collection::vec(proptest::collection::vec(op(), 1..4), 2..30),
        split in any::<prop::sample::Index>(),
    ) {
        let changes: Vec<Vec<Change>> = steps.iter().map(|ops| {
            let mut by_path: HashMap<String, Change> = HashMap::new();
            for o in ops {
                let c = change(o);
                by_path.insert(c.0.clone(), c);
            }
            by_path.into_values().collect()
        }).collect();
        let at = split.index(changes.len() - 1);
        let mut whole = Replay::default();
        let mut first = Replay::default();
        for (seq, c) in changes.iter().enumerate() {
            whole.apply(c, seq as u64);
            if seq <= at {
                first.apply(c, seq as u64);
            }
        }
        let mut restored = Replay::restore(&tree_changes(&first), at as u64, &first.snapshot())
            .expect("a snapshot of the same tree restores");
        prop_assert_eq!(restored.stats.resolutions, 0);
        prop_assert_eq!(restored.links(), first.links());
        for (seq, c) in changes.iter().enumerate().skip(at + 1) {
            restored.apply(c, seq as u64);
            first.apply(c, seq as u64);
        }
        prop_assert_eq!(restored.links(), whole.links());
        // Intervals that closed after the split, and links still open, agree; a restored link's
        // start is the split, where the index already holds its open row.
        let after = |r: &Replay| -> Vec<(Link, u64)> {
            let mut v: Vec<_> = r.closed.iter().filter(|i| i.to > at as u64).map(|i| (i.link.clone(), i.to)).collect();
            v.sort();
            v
        };
        prop_assert_eq!(after(&restored), after(&first));
    }
}

/// The memo shares one answer across a folder, but not with a file the tsconfig singles out, nor
/// across extensions (oxc_resolver doesn't apply a tsconfig to a .js file unless allowJs is on).
#[test]
fn memo_is_not_shared_with_files_a_tsconfig_selects() {
    let mut r = Replay::default();
    r.apply(
        &[
            put(
                "tsconfig.json",
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}},"exclude":["app/b.ts","dist"]}"#,
            ),
            put("src/util.ts", ""),
            put("app/a.ts", "import '@/util';"),
        ],
        0,
    );
    r.apply(
        &[
            put("app/b.ts", "import '@/util';"),
            put("app/c.ts", "import '@/util';"),
            put("app/d.js", "import '@/util';"),
        ],
        1,
    );
    let links = r.links();
    assert_eq!(links, from_scratch(r.tree()));
    assert!(links.contains(&imp("app/a.ts", "src/util.ts")));
    assert!(links.contains(&imp("app/c.ts", "src/util.ts")));
    assert!(!links.iter().any(|l| l.1 == "app/b.ts" || l.1 == "app/d.js"));
    assert!(r.stats.memo_hits >= 1, "c.ts takes a.ts's answer");
}

/// A tsconfig edit that leaves its folder's options alone re-resolves nothing, except a file the
/// edit singles out, and an edit to the options re-resolves the folder.
#[test]
fn a_tsconfig_edit_re_resolves_only_what_it_changes() {
    let config = |extra: &str| {
        format!(r#"{{"compilerOptions":{{"baseUrl":".","paths":{{"@/*":["src/*"]}}}}{extra}}}"#)
    };
    let mut r = Replay::default();
    r.apply(
        &[
            put("tsconfig.json", &config("")),
            put("other/tsconfig.json", r#"{"include":["*.ts"]}"#),
            put("src/util.ts", ""),
            put("src/a.ts", "import '@/util';"),
            put("src/b.ts", "import '@/util';"),
        ],
        0,
    );
    assert!(r.links().contains(&imp("src/b.ts", "src/util.ts")));
    let before = r.stats.resolutions;
    // `references` and `include` don't change what src/a.ts and src/b.ts resolve.
    r.apply(
        &[put(
            "tsconfig.json",
            &config(r#","include":["src"],"references":[{"path":"./other"}]"#),
        )],
        1,
    );
    assert_eq!(r.links(), from_scratch(r.tree()));
    assert_eq!(r.stats.resolutions, before, "nothing re-resolves");
    // Excluding src/b.ts takes it out of the project: its alias no longer resolves.
    r.apply(
        &[put("tsconfig.json", &config(r#","exclude":["src/b.ts"]"#))],
        2,
    );
    assert_eq!(r.links(), from_scratch(r.tree()));
    assert!(!r.links().contains(&imp("src/b.ts", "src/util.ts")));
    assert!(r.links().contains(&imp("src/a.ts", "src/util.ts")));
    // A new alias target moves both.
    r.apply(
        &[
            put("lib/util.ts", ""),
            put(
                "tsconfig.json",
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["lib/*"]}}}"#,
            ),
        ],
        3,
    );
    assert_eq!(r.links(), from_scratch(r.tree()));
    assert!(r.links().contains(&imp("src/a.ts", "lib/util.ts")));
    assert!(r.links().contains(&imp("src/b.ts", "lib/util.ts")));
}

#[test]
fn rust_modules_crates_and_use_paths() {
    let c = [
        put("Cargo.toml", "[workspace]\nmembers = [\"core\", \"app\"]\n"),
        put("core/Cargo.toml", "[package]\nname = \"my-core\"\n"),
        put(
            "core/src/lib.rs",
            "pub mod ids;\nmod net;\npub struct Root;\n",
        ),
        put(
            "core/src/ids.rs",
            "use crate::Root;\nuse super::net::tcp;\n",
        ),
        put("core/src/net/mod.rs", "mod tcp;\nuse self::tcp::Conn;\n"),
        put(
            "core/src/net/tcp.rs",
            "use super::super::ids::Id;\nuse std::io;\n#[cfg(test)]\nmod tests { use super::*; }\n",
        ),
        put("app/Cargo.toml", "[package]\nname = \"app\"\n"),
        put(
            "app/src/main.rs",
            "mod cli;\n#[path = \"gen/out.rs\"]\nmod out;\nuse my_core::ids::Id;\nuse serde::Serialize;\nuse cli::Args;\n",
        ),
        put("app/src/cli.rs", "use crate::out;\nmod missing;\n"),
        put("app/src/gen/out.rs", ""),
        put("app/tests/e2e.rs", "mod common;\nuse app_helpers::x;\n"),
        put("app/tests/common/mod.rs", ""),
    ];
    let got: BTreeSet<Link> = links_of(&c);
    let want: BTreeSet<Link> = [
        ("core/src/lib.rs", "core/src/ids.rs"),
        ("core/src/lib.rs", "core/src/net/mod.rs"),
        ("core/src/ids.rs", "core/src/lib.rs"),
        ("core/src/ids.rs", "core/src/net/tcp.rs"),
        ("core/src/net/mod.rs", "core/src/net/tcp.rs"),
        ("core/src/net/tcp.rs", "core/src/ids.rs"),
        ("app/src/main.rs", "app/src/cli.rs"),
        ("app/src/main.rs", "app/src/gen/out.rs"),
        ("app/src/main.rs", "core/src/ids.rs"),
        // `out` is a `#[path]` module: the walk stops at the file that declares it.
        ("app/src/cli.rs", "app/src/main.rs"),
        ("app/tests/e2e.rs", "app/tests/common/mod.rs"),
    ]
    .into_iter()
    .map(|(a, b)| imp(a, b))
    .collect();
    assert_eq!(got, want);
}

#[test]
fn a_rust_crate_rename_moves_its_links() {
    let mut r = Replay::default();
    r.apply(
        &[
            put("a/Cargo.toml", "[package]\nname = \"alpha\"\n"),
            put("a/src/lib.rs", ""),
            put("b/src/main.rs", "use beta::X;\n"),
        ],
        0,
    );
    assert!(r.links().is_empty());
    r.apply(&[put("a/Cargo.toml", "[package]\nname = \"beta\"\n")], 1);
    assert_eq!(
        r.links(),
        [imp("b/src/main.rs", "a/src/lib.rs")].into_iter().collect()
    );
    assert_eq!(r.links(), from_scratch(r.tree()));
}

#[test]
fn java_classes_packages_and_modules() {
    let j = "src/main/java/com/acme";
    let c = [
        put("pom.xml", "<project/>"),
        put("lib/build.gradle", ""),
        put(
            "lib/src/main/java/com/acme/util/Strings.java",
            "package com.acme.util;\n",
        ),
        put(
            &format!("{j}/app/Main.java"),
            "package com.acme.app;\nimport java.util.List;\nimport com.acme.util.*;\n\
             import static com.acme.util.Strings.join;\nimport com.acme.model.Order.Line;\n\
             import com.acme.model.Missing;\nimport org.slf4j.Logger;\n",
        ),
        put(
            &format!("{j}/model/Order.java"),
            "package com.acme.model;\n",
        ),
        // No build file above: the root comes from the path and the package.
        put("tools/gen/x/Gen.java", "package x;\nimport y.Helper;\n"),
        put("tools/gen/y/Helper.java", "package y;\n"),
    ];
    let want: BTreeSet<Link> = [
        (
            "src/main/java/com/acme/app/Main.java",
            "lib/src/main/java/com/acme/util/",
        ),
        (
            "src/main/java/com/acme/app/Main.java",
            "lib/src/main/java/com/acme/util/Strings.java",
        ),
        (
            "src/main/java/com/acme/app/Main.java",
            "src/main/java/com/acme/model/Order.java",
        ),
        ("tools/gen/x/Gen.java", "tools/gen/y/Helper.java"),
    ]
    .into_iter()
    .map(|(a, b)| imp(a, b))
    .collect();
    assert_eq!(links_of(&c), want);
}

#[test]
fn csharp_namespaces_map_to_project_folders() {
    let c = [
        put(
            "src/Acme.Billing/Acme.Billing.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>",
        ),
        put(
            "src/Acme.Billing/Invoices/Invoice.cs",
            "namespace Acme.Billing.Invoices;\n",
        ),
        put(
            "src/Acme.Billing/Util/Strings.cs",
            "namespace Acme.Billing.Util;\n",
        ),
        put(
            "src/Web/Web.csproj",
            "<Project><PropertyGroup><RootNamespace>Acme.Web</RootNamespace></PropertyGroup></Project>",
        ),
        put(
            "src/Web/Program.cs",
            "using System.Text;\nusing Acme.Billing.Invoices;\nusing static Acme.Billing.Util.Strings;\n\
             using Acme.Billing.Flat;\nusing Newtonsoft.Json;\n",
        ),
    ];
    let want: BTreeSet<Link> = [
        imp("src/Web/Program.cs", "src/Acme.Billing/Invoices/"),
        imp("src/Web/Program.cs", "src/Acme.Billing/Util/Strings.cs"),
        (
            LinkKind::Package,
            "src/Web/Program.cs".into(),
            "src/Acme.Billing/Acme.Billing.csproj".into(),
        ),
    ]
    .into_iter()
    .collect();
    assert_eq!(links_of(&c), want);
}
