//! Resolution for Go, Python and PHP (IDX-23), over the replay's tree as oxc_resolver's is for
//! TypeScript. Every path a resolution looks at is logged on the [`FsState`], so it becomes a key in
//! the reverse index; so does one synthetic key per language (`\0go`, `\0py`, `\0php`), which the
//! replay dirties whenever a manifest of that language appears, goes or changes, since a new
//! go.mod, pyproject.toml or composer.json can answer an import that waited on no path.
//!
//! - Go: the longest module path (go.mod `module`, or a `replace` to a folder) that prefixes the
//!   import names a folder; the link goes to that package folder (`dir/`), since Go imports name
//!   packages, not files. Not found: the standard library (no dot in the first segment) or an
//!   external module.
//! - Python: `a.b` is `a/b.py` or `a/b/__init__.py` under a package root: the folders of
//!   pyproject.toml and setup.cfg files with their declared roots and `src/`, the importer's top
//!   folder and the tree's root. `from a import b` tries the submodule `a/b` first. Relative imports
//!   start at the importer's folder. A top-level name that matches a pyproject's distribution name
//!   links to that pyproject, as a bare npm import links to a package.json.
//! - PHP: a `use`d class goes through composer.json `autoload` psr-4 (longest prefix first), then
//!   psr-0; a literal `require`/`include` is relative to the file's folder.
//! - Rust: see [`rs`]. A `mod`, `self`, `super` or `crate` path walks module files from the
//!   importer's module or crate root; another first segment is a local module, then a crate whose
//!   Cargo.toml is in the tree, then the standard library, then external.
//! - Java: see [`java`]. A class is `<root>/a/b/C.java` under the importer's own source root (from
//!   its path and package) or a module's `src/main/java` or `src/test/java`; a `.*` import links to
//!   the package folder, as Go does.
//! - C#: see [`cs`]. A namespace maps to folders under the .csproj whose root namespace prefixes
//!   it, as .NET lays projects out.

use std::collections::BTreeMap;

use cartoline_parse::Fact;

use crate::fs::FsState;
use crate::replay::{LinkKind, Outcome};

/// A manifest's fields and their values.
type Fields = Vec<(String, serde_json::Value)>;

/// The manifests of one language family, by path: what the resolvers read.
#[derive(Default, Clone)]
pub struct LangIndex {
    manifests: BTreeMap<String, (&'static str, Fields)>,
    derived: Option<Derived>,
}

#[derive(Default, Clone)]
struct Derived {
    /// Module path -> folder.
    go: Vec<(String, String)>,
    /// Package roots, sorted.
    py_roots: Vec<String>,
    /// Normalised distribution name -> pyproject path.
    py_dists: BTreeMap<String, String>,
    /// (namespace prefix, folder), longest prefix first.
    psr4: Vec<(String, String)>,
    psr0: Vec<(String, String)>,
    /// Crate name (`-` as `_`) -> its library root file, from each Cargo.toml with a package.
    rs_crates: BTreeMap<String, String>,
    /// Package folders (a Cargo.toml with a package), with the library root, longest first.
    rs_pkgs: Vec<(String, String)>,
    /// Source roots of the Maven and Gradle modules, sorted.
    java_roots: Vec<String>,
    /// (root namespace, project folder, .csproj path), longest namespace first.
    cs: Vec<(String, String, String)>,
}

/// The synthetic key of a manifest kind's language, if it has one.
pub fn lang_key(kind: &str) -> Option<&'static str> {
    if kind.starts_with("manifest-go") {
        Some("\0go")
    } else if kind.starts_with("manifest-py") {
        Some("\0py")
    } else if kind.starts_with("manifest-php") {
        Some("\0php")
    } else if kind.starts_with("manifest-rs") {
        Some("\0rs")
    } else if kind.starts_with("manifest-java") {
        Some("\0java")
    } else if kind.starts_with("manifest-cs") {
        Some("\0cs")
    } else {
        None
    }
}

fn dir(p: &str) -> &str {
    p.rsplit_once('/').map_or("", |(d, _)| d)
}

/// `d` joined with a relative path, `..` and `.` folded; `None` above the root.
pub fn join(d: &str, rest: &str) -> Option<String> {
    let mut parts: Vec<&str> = d.split('/').filter(|s| !s.is_empty()).collect();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn py_name(n: &str) -> String {
    n.to_lowercase().replace(['-', '.'], "_")
}

impl LangIndex {
    /// Records a manifest's facts (`None`: gone).
    pub fn update(&mut self, path: &str, kind: &'static str, facts: Option<&[Fact]>) {
        match facts {
            Some(f) => {
                let fields = f
                    .iter()
                    .filter_map(|x| match x {
                        Fact::Manifest { field, value } => {
                            Some((field.clone(), serde_json::from_str(value).ok()?))
                        }
                        _ => None,
                    })
                    .collect();
                self.manifests.insert(path.to_owned(), (kind, fields));
            }
            None => {
                self.manifests.remove(path);
            }
        }
        self.derived = None;
    }

    fn derived(&mut self) -> &Derived {
        if self.derived.is_none() {
            let mut d = Derived::default();
            for (path, (kind, fields)) in &self.manifests {
                let at = dir(path);
                let get = |k: &str| fields.iter().find(|(f, _)| f == k).map(|(_, v)| v);
                match *kind {
                    "manifest-go/mod" => {
                        if let Some(m) = get("module").and_then(|v| v.as_str()) {
                            d.go.push((m.to_owned(), at.to_owned()));
                        }
                        for pair in get("replace")
                            .and_then(|v| v.as_array())
                            .into_iter()
                            .flatten()
                        {
                            if let (Some(old), Some(Some(new))) = (
                                pair.get(0).and_then(|v| v.as_str()),
                                pair.get(1).and_then(|v| v.as_str()).map(|n| join(at, n)),
                            ) {
                                d.go.push((old.to_owned(), new));
                            }
                        }
                    }
                    "manifest-py/pyproject" | "manifest-py/setup" => {
                        d.py_roots.push(at.to_owned());
                        d.py_roots.extend(join(at, "src"));
                        for r in get("roots")
                            .and_then(|v| v.as_array())
                            .into_iter()
                            .flatten()
                        {
                            if let Some(r) = r.as_str().and_then(|r| join(at, r)) {
                                d.py_roots.push(r);
                            }
                        }
                        if let Some(n) = get("name").and_then(|v| v.as_str()) {
                            d.py_dists.entry(py_name(n)).or_insert_with(|| path.clone());
                        }
                    }
                    "manifest-php/composer" => {
                        for (key, out) in [("psr-4", &mut d.psr4), ("psr-0", &mut d.psr0)] {
                            for (prefix, dirs) in
                                get(key).and_then(|v| v.as_object()).into_iter().flatten()
                            {
                                for dir in dirs
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|x| x.as_str())
                                {
                                    if let Some(f) = join(at, dir) {
                                        out.push((prefix.clone(), f));
                                    }
                                }
                            }
                        }
                    }
                    "manifest-rs/cargo" => {
                        if let Some(n) = get("name").and_then(|v| v.as_str()) {
                            let lib = get("lib_path")
                                .and_then(|v| v.as_str())
                                .unwrap_or("src/lib.rs");
                            if let Some(lib) = join(at, lib) {
                                let crate_name = get("lib_name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(n)
                                    .replace('-', "_");
                                d.rs_crates.entry(crate_name).or_insert_with(|| lib.clone());
                                d.rs_pkgs.push((at.to_owned(), lib));
                            }
                        }
                    }
                    "manifest-java/pom" | "manifest-java/gradle" => {
                        for r in ["src/main/java", "src/test/java"] {
                            d.java_roots.extend(join(at, r));
                        }
                    }
                    "manifest-cs/csproj" => {
                        let stem = path.rsplit('/').next().unwrap_or(path);
                        let ns = get("root_namespace")
                            .and_then(|v| v.as_str())
                            .unwrap_or(stem.trim_end_matches(".csproj"));
                        d.cs.push((ns.to_owned(), at.to_owned(), path.clone()));
                    }
                    _ => {}
                }
            }
            d.cs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
            d.java_roots.sort();
            d.java_roots.dedup();
            d.rs_pkgs
                .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
            // Longest first, then by name: one answer whatever the manifests' order.
            d.go.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
            d.psr4
                .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
            d.psr0
                .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
            d.py_roots.sort();
            d.py_roots.dedup();
            self.derived = Some(d);
        }
        self.derived.as_ref().expect("just built")
    }

    /// Resolves one reference of a Go, Python or PHP file. Every path probed is logged on `st`.
    pub fn resolve(&mut self, kind: &str, st: &mut FsState, from: &str, spec: &str) -> Outcome {
        let d = self.derived();
        if kind.starts_with("go-imports") {
            go(d, st, from, spec)
        } else if kind.starts_with("py-imports") {
            py(d, st, from, spec)
        } else if kind.starts_with("rs-imports") {
            rs(d, st, from, spec)
        } else if kind.starts_with("java-imports") {
            java(d, st, from, spec)
        } else if kind.starts_with("cs-imports") {
            cs(d, st, from, spec)
        } else {
            php(d, st, from, spec)
        }
    }
}

fn file(st: &mut FsState, p: &str) -> bool {
    st.note(p);
    st.files.contains_key(p)
}

fn link(from: &str, to: String) -> Outcome {
    Outcome::Link((LinkKind::Import, from.to_owned(), to))
}

fn go(d: &Derived, st: &mut FsState, from: &str, spec: &str) -> Outcome {
    st.note("\0go");
    let hit = d.go.iter().find(|(m, _)| {
        spec == m
            || spec
                .strip_prefix(m.as_str())
                .is_some_and(|r| r.starts_with('/'))
    });
    match hit {
        Some((m, folder)) => {
            let Some(target) = join(folder, spec[m.len()..].trim_start_matches('/')) else {
                return Outcome::Unresolved;
            };
            st.note(&target);
            if st.is_dir(&target) {
                link(from, format!("{target}/"))
            } else {
                Outcome::Unresolved
            }
        }
        None if spec.split('/').next().is_some_and(|s| s.contains('.')) => Outcome::External,
        None => Outcome::Builtin,
    }
}

fn py(d: &Derived, st: &mut FsState, from: &str, spec: &str) -> Outcome {
    st.note("\0py");
    let (module, name) = match spec.split_once(':') {
        Some((m, n)) => (m, Some(n).filter(|n| *n != "*")),
        None => (spec, None),
    };
    let dots = module.chars().take_while(|c| *c == '.').count();
    let rest = module[dots..].replace('.', "/");
    let bases: Vec<String> = if dots > 0 {
        let mut b = dir(from).to_owned();
        for _ in 1..dots {
            match join(&b, "..") {
                Some(up) => b = up,
                None => return Outcome::Unresolved,
            }
        }
        vec![b]
    } else {
        // Roots holding the importer first (nearest first), then the rest, then its top folder and
        // the root.
        let mut near: Vec<&String> = d
            .py_roots
            .iter()
            .filter(|r| r.is_empty() || from.starts_with(&format!("{r}/")))
            .collect();
        near.sort_by_key(|r| std::cmp::Reverse(r.len()));
        let mut v: Vec<String> = near.into_iter().cloned().collect();
        v.extend(d.py_roots.iter().cloned());
        v.push(from.split_once('/').map_or("", |(t, _)| t).to_owned());
        v.push(String::new());
        let mut seen = std::collections::HashSet::new();
        v.retain(|x| seen.insert(x.clone()));
        v
    };
    for base in &bases {
        let Some(full) = join(base, &rest) else {
            continue;
        };
        if let Some(n) = name {
            let Some(sub) = join(&full, &n.replace('.', "/")) else {
                continue;
            };
            for p in [format!("{sub}.py"), format!("{sub}/__init__.py")] {
                if file(st, &p) {
                    return link(from, p);
                }
            }
        }
        if !rest.is_empty() || dots > 0 {
            let mut probes = vec![format!("{full}/__init__.py")];
            if !rest.is_empty() {
                probes.insert(0, format!("{full}.py"));
            }
            for p in probes {
                if file(st, p.trim_start_matches('/')) {
                    return link(from, p.trim_start_matches('/').to_owned());
                }
            }
        }
    }
    if dots > 0 {
        return Outcome::Unresolved;
    }
    let top = py_name(module.split('.').next().unwrap_or(module));
    match d.py_dists.get(&top) {
        Some(p) => Outcome::Link((LinkKind::Package, from.to_owned(), p.clone())),
        None => Outcome::External,
    }
}

fn php(d: &Derived, st: &mut FsState, from: &str, spec: &str) -> Outcome {
    st.note("\0php");
    if spec.ends_with(".php") || spec.contains('/') {
        // A literal include, relative to the file's folder; an absolute path is never followed.
        if spec.starts_with('/') {
            return Outcome::Unresolved;
        }
        return match join(dir(from), spec) {
            Some(p) if file(st, &p) => link(from, p),
            _ => Outcome::Unresolved,
        };
    }
    let class = spec.trim_start_matches('\\');
    let mut matched = false;
    for (prefix, folder) in &d.psr4 {
        if let Some(rest) = class.strip_prefix(prefix.as_str()) {
            matched = true;
            if let Some(p) = join(folder, &format!("{}.php", rest.replace('\\', "/")))
                && file(st, &p)
            {
                return link(from, p);
            }
        }
    }
    for (prefix, folder) in &d.psr0 {
        if class.starts_with(prefix.as_str()) {
            matched = true;
            // PSR-0: namespace separators are folders, and so are underscores in the class name.
            let (ns, name) = class.rsplit_once('\\').unwrap_or(("", class));
            let rel = if ns.is_empty() {
                name.replace('_', "/")
            } else {
                format!("{}/{}", ns.replace('\\', "/"), name.replace('_', "/"))
            };
            if let Some(p) = join(folder, &format!("{rel}.php"))
                && file(st, &p)
            {
                return link(from, p);
            }
        }
    }
    if matched {
        Outcome::Unresolved
    } else {
        Outcome::External
    }
}

fn stem(p: &str) -> &str {
    let b = p.rsplit('/').next().unwrap_or(p);
    b.strip_suffix(".rs").unwrap_or(b)
}

fn parent(d: &str) -> Option<String> {
    (!d.is_empty()).then(|| dir(d).to_owned())
}

/// The folder a file's child modules live in: its own for mod.rs, lib.rs, main.rs, build.rs and a
/// crate root under tests, examples, benches or src/bin; `a/b` for `a/b.rs`.
fn module_dir(from: &str, root: &str) -> String {
    let b = stem(from);
    if from == root || matches!(b, "mod" | "lib" | "main" | "build") {
        dir(from).to_owned()
    } else {
        join(dir(from), b).unwrap_or_default()
    }
}

/// The first of these files that exists.
fn first(st: &mut FsState, probes: &[String]) -> Option<String> {
    probes.iter().find(|p| file(st, p)).cloned()
}

/// The importer's crate: its root folder and root file. A crate under tests, examples, benches or
/// src/bin is that file (or its folder's main.rs); otherwise the package's library, or main.rs.
/// No Cargo.toml above: the nearest `src` folder, else the file's own.
fn crate_root(d: &Derived, st: &mut FsState, from: &str) -> (String, Option<String>) {
    let pkg = d
        .rs_pkgs
        .iter()
        .find(|(p, _)| p.is_empty() || from.starts_with(&format!("{p}/")));
    if let Some((p, lib)) = pkg {
        let at = |x: &str| join(p, x).unwrap_or_default();
        let rel = if p.is_empty() {
            from
        } else {
            &from[p.len() + 1..]
        };
        for f in ["tests", "examples", "benches", "src/bin"] {
            if let Some(rest) = rel.strip_prefix(&format!("{f}/")) {
                return match rest.split_once('/') {
                    None => (at(f), Some(from.to_owned())),
                    Some((sub, _)) => {
                        let r = at(&format!("{f}/{sub}"));
                        let main = format!("{r}/main.rs");
                        (r, Some(main))
                    }
                };
            }
        }
        if rel == "build.rs" {
            return (p.clone(), Some(from.to_owned()));
        }
        let r = dir(lib).to_owned();
        let main = join(&r, "main.rs").unwrap_or_default();
        let root = first(st, &[lib.clone(), main]);
        return (r, root);
    }
    let mut r = dir(from).to_owned();
    loop {
        if r == "src" || r.ends_with("/src") {
            let root = first(st, &[format!("{r}/lib.rs"), format!("{r}/main.rs")]);
            return (r, root);
        }
        match parent(&r) {
            Some(p) => r = p,
            None => return (dir(from).to_owned(), Some(from.to_owned())),
        }
    }
}

/// The file that owns module folder `m`: `m.rs` or `m/mod.rs`, or the crate root for its folder.
fn owner(st: &mut FsState, m: &str, root_dir: &str, root: &Option<String>) -> Option<String> {
    if m == root_dir {
        return root.clone();
    }
    first(st, &[format!("{m}.rs"), format!("{m}/mod.rs")])
}

/// Walks `segs` down module files from folder `m`; the deepest module file found, else `own`.
fn walk_mods(st: &mut FsState, m: &str, segs: &[&str], own: Option<String>) -> Option<String> {
    let (mut m, mut found) = (m.to_owned(), own);
    for s in segs {
        let Some(next) = join(&m, s) else { break };
        match first(st, &[format!("{next}.rs"), format!("{next}/mod.rs")]) {
            Some(f) => {
                found = Some(f);
                m = next;
            }
            None => break,
        }
    }
    found
}

fn rs_link(from: &str, to: Option<String>) -> Outcome {
    match to {
        // ponytail: a path into the file's own module is resolved but draws no edge; Builtin is
        // the outcome that counts as resolved without a link.
        Some(t) if t == from => Outcome::Builtin,
        Some(t) => link(from, t),
        None => Outcome::Unresolved,
    }
}

/// Rust: `mod:x` is `x.rs` or `x/mod.rs` in the importer's module folder; `path:p` is relative to
/// the importer's folder. A use path's leading `crate`, `self` or `super`s pick the folder to walk
/// from; the walk links to the deepest module file the path names, or the module's own file when
/// the path names an item in it. Any other first segment: a child module of the importer, a module
/// at the crate root (2015 paths), a crate with a Cargo.toml in the tree (walked from its library
/// root), std/core/alloc/proc_macro/test, else an external crate. A `use` of a `#[path]` module
/// counts as external (ponytail: the resolver doesn't see the file's own `mod` lines).
fn rs(d: &Derived, st: &mut FsState, from: &str, spec: &str) -> Outcome {
    st.note("\0rs");
    if let Some(p) = spec.strip_prefix("path:") {
        return match join(dir(from), p) {
            Some(t) if !p.starts_with('/') && file(st, &t) => link(from, t),
            _ => Outcome::Unresolved,
        };
    }
    let (root_dir, root) = crate_root(d, st, from);
    let m = module_dir(from, root.as_deref().unwrap_or(""));
    if let Some(name) = spec.strip_prefix("mod:") {
        let Some(base) = join(&m, name) else {
            return Outcome::Unresolved;
        };
        return rs_link(
            from,
            first(st, &[format!("{base}.rs"), format!("{base}/mod.rs")]),
        );
    }
    let segs: Vec<&str> = spec.split("::").collect();
    match segs[0] {
        "crate" => {
            let to = walk_mods(st, &root_dir, &segs[1..], root.clone());
            rs_link(from, to)
        }
        "self" => rs_link(from, walk_mods(st, &m, &segs[1..], Some(from.to_owned()))),
        "super" => {
            let ups = segs.iter().take_while(|s| **s == "super").count();
            let mut at = m;
            for _ in 0..ups {
                if at == root_dir {
                    return Outcome::Unresolved;
                }
                match parent(&at) {
                    Some(p) => at = p,
                    None => return Outcome::Unresolved,
                }
            }
            let own = owner(st, &at, &root_dir, &root);
            rs_link(from, walk_mods(st, &at, &segs[ups..], own))
        }
        first_seg => {
            for base in [m.as_str(), root_dir.as_str()] {
                if let Some(to) = walk_mods(st, base, &segs, None) {
                    return rs_link(from, Some(to));
                }
            }
            if let Some(lib) = d.rs_crates.get(first_seg).cloned() {
                if !file(st, &lib) {
                    return Outcome::Unresolved;
                }
                let to = walk_mods(st, dir(&lib), &segs[1..], Some(lib.clone()));
                return rs_link(from, to);
            }
            // A capitalised first segment is an item in scope (`use Kind::*` of an enum in the
            // file), never a crate: crate names are lower case.
            if matches!(first_seg, "std" | "core" | "alloc" | "proc_macro" | "test")
                || first_seg.starts_with(|c: char| c.is_ascii_uppercase())
            {
                Outcome::Builtin
            } else {
                Outcome::External
            }
        }
    }
}

/// Java: the importer's source root is its folder less its package's folders; the module roots
/// follow. `a.b.C` is `a/b/C.java`; a nested class or a static member, `a.b.C.D` or `a.b.C.m`,
/// falls back to `a/b/C.java`. `a.b.*` links to the folder `a/b/`, or to `a/b.java` when `b`
/// is a class. Not found: java, javax and jdk are built in; a package folder that exists means
/// unresolved; anything else is external.
fn java(d: &Derived, st: &mut FsState, from: &str, spec: &str) -> Outcome {
    st.note("\0java");
    let Some((pkg, name)) = spec.split_once(':') else {
        return Outcome::Unresolved;
    };
    let here = dir(from);
    let pdir = pkg.replace('.', "/");
    let own = if pkg.is_empty() {
        Some(here.to_owned())
    } else if here == pdir {
        Some(String::new())
    } else {
        here.strip_suffix(&format!("/{pdir}")).map(str::to_owned)
    };
    let mut roots: Vec<String> = own
        .into_iter()
        .chain(d.java_roots.iter().cloned())
        .collect();
    let mut seen = std::collections::HashSet::new();
    roots.retain(|r| seen.insert(r.clone()));
    let mut segs: Vec<&str> = name.split('.').collect();
    if segs.iter().any(|s| s.is_empty() || *s == "..") {
        return Outcome::Unresolved;
    }
    let star = segs.last() == Some(&"*");
    if star {
        segs.pop();
    }
    if segs.is_empty() {
        return Outcome::Unresolved;
    }
    let upper = |s: &str| s.starts_with(|c: char| c.is_ascii_uppercase());
    for root in &roots {
        if star {
            let Some(folder) = join(root, &segs.join("/")) else {
                continue;
            };
            st.note(&folder);
            if st.is_dir(&folder) && !folder.is_empty() {
                return link(from, format!("{folder}/"));
            }
        }
        // The class, then its outer classes while the dropped part is a class name.
        let mut k = segs.len();
        while k > 0 {
            if let Some(p) = join(root, &format!("{}.java", segs[..k].join("/")))
                && file(st, &p)
            {
                return if p == from {
                    Outcome::Builtin
                } else {
                    link(from, p)
                };
            }
            if !(k > 1 && upper(segs[k - 2])) {
                break;
            }
            k -= 1;
        }
    }
    if matches!(segs[0], "java" | "javax" | "jdk") {
        return Outcome::Builtin;
    }
    let pkg_of: Vec<&str> = segs.iter().take_while(|s| !upper(s)).copied().collect();
    let known = !pkg_of.is_empty()
        && roots.iter().any(|r| {
            join(r, &pkg_of.join("/")).is_some_and(|f| {
                st.note(&f);
                st.is_dir(&f)
            })
        });
    if known {
        Outcome::Unresolved
    } else {
        Outcome::External
    }
}

/// C#: the projects whose root namespace is the spec or prefixes it, longest first. Under each,
/// the rest of the name is a file (`A/B/C.cs`, for an alias or a `using static` of a type) or a
/// folder (`A/B/`, for a namespace). A name in a project that no file or folder mirrors links to
/// the .csproj, as a package link. Not found: `System` is built in; anything else is external.
fn cs(d: &Derived, st: &mut FsState, from: &str, spec: &str) -> Outcome {
    st.note("\0cs");
    let name = spec.strip_prefix("static:").unwrap_or(spec);
    if name.split('.').any(str::is_empty) {
        return Outcome::Unresolved;
    }
    let hits: Vec<(&str, &str, &str)> =
        d.cs.iter()
            .filter_map(|(ns, at, proj)| {
                let rest = if name == ns {
                    ""
                } else {
                    name.strip_prefix(ns.as_str())?.strip_prefix('.')?
                };
                Some((rest, at.as_str(), proj.as_str()))
            })
            .collect();
    for (rest, at, _) in &hits {
        let rel = rest.replace('.', "/");
        if !rel.is_empty() {
            if let Some(f) = join(at, &format!("{rel}.cs"))
                && file(st, &f)
            {
                return if f == from {
                    Outcome::Builtin
                } else {
                    link(from, f)
                };
            }
            if let Some(folder) = join(at, &rel) {
                st.note(&folder);
                if st.is_dir(&folder) {
                    return link(from, format!("{folder}/"));
                }
            }
        }
    }
    if let Some((_, _, proj)) = hits.first() {
        return Outcome::Link((LinkKind::Package, from.to_owned(), (*proj).to_owned()));
    }
    if name == "System" || name.starts_with("System.") {
        Outcome::Builtin
    } else {
        Outcome::External
    }
}
