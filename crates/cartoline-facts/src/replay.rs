//! The replay engine (IDX-06): the production form of bench.mjs `makeIndex()`.
//!
//! Steps are applied oldest first. Each holds the tracked paths a commit changed, with their new
//! facts. A reference (file, specifier) is resolved by oxc_resolver over [`ReplayFs`], which logs
//! every path the resolution asked about; those paths are the keys it waits on (the reverse index).
//! A step re-resolves only the references waiting on a key whose existence or served content
//! changed, plus the new references. Each link counts its supporting references, and an interval
//! `[from, to)` opens when the count leaves zero and closes when it returns there. A link that
//! closes and reopens within one step is left open.
//!
//! Keys are interned: the log the resolver's file system writes, the reverse index and each
//! reference's key list hold `u32` ids, and a resolution is memoised per (folder, importer
//! extension, specifier) while none of the keys it read has changed (IDX-06). A tsconfig that tells
//! two files of one folder apart other than by a literal file name turns the memo off for what it
//! covers, and a file it names is resolved on its own. Each importer gets one cold resolver. The
//! tsconfig discovery picks is memoised the same way per (folder, extension), and an edit to a
//! tsconfig's content re-resolves only the references whose folder's tsconfig now reads
//! differently to a resolution ([`projection`]).
//!
//! ponytail: link endpoints are still `String` paths, and the resolver itself (oxc_resolver over
//! `ReplayFs`) is the floor, not the research prototype's candidate-list lookup. Resolutions that
//! survive the memos are the ones a changed manifest or a new folder really asks.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use cartoline_parse::manifest::{is_package_json, resolution_json};
use cartoline_parse::{BlobFacts, Fact, extractor_for};
use oxc_resolver::{ResolveError, ResolveOptions, ResolverGeneric, TsConfig, TsconfigDiscovery};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::fs::{FsState, ReplayFs, Strs, to_abs, to_rel};
use crate::lang::{LangIndex, lang_key};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LinkKind {
    /// File to file.
    Import,
    /// File to a workspace package's package.json, for a bare specifier the resolver can't follow
    /// into the package (its entry point is a build output, not in git).
    Package,
}

impl LinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Package => "package",
        }
    }
}

/// (kind, from path, to path).
pub type Link = (LinkKind, String, String);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Interval {
    pub link: Link,
    pub from: u64,
    pub to: u64,
}

/// What one reference resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Link(Link),
    /// A bare specifier with no workspace package of that name: an npm dependency.
    External,
    /// A Node built-in, or a path the browser field ignores.
    Builtin,
    Unresolved,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub steps: u64,
    pub resolutions: u64,
    /// The most references one step re-resolved.
    pub max_in_step: usize,
    /// References settled from the memo instead of by a resolution.
    pub memo_hits: u64,
    /// Time spent inside [`Replay::apply`], in nanoseconds: the replay without its writes.
    pub apply_ns: u64,
}

struct Ref {
    from: String,
    spec: String,
    /// `from`'s folder and extension and `spec`, interned in `Replay::names`: the memo's key.
    dir: u32,
    ext: u32,
    spec_id: u32,
    outcome: Outcome,
    /// The ids in `FsState::strs` of the keys this reference waits on, sorted.
    keys: Vec<u32>,
    /// What the shared tsconfig of its folder and extension meant to its resolution
    /// ([`TsLookup::proj`]); `None` when it didn't take one, so a tsconfig edit re-resolves it.
    ts: Option<Arc<str>>,
}

/// What a resolution answered, without its importer: shared by every file of a folder.
#[derive(Clone)]
enum MemoOutcome {
    Import(String),
    Package(String),
    External,
    Builtin,
    Unresolved,
}

impl MemoOutcome {
    fn of(o: &Outcome) -> Self {
        match o {
            Outcome::Link((LinkKind::Import, _, to)) => Self::Import(to.clone()),
            Outcome::Link((LinkKind::Package, _, to)) => Self::Package(to.clone()),
            Outcome::External => Self::External,
            Outcome::Builtin => Self::Builtin,
            Outcome::Unresolved => Self::Unresolved,
        }
    }

    fn for_importer(&self, from: &str) -> Outcome {
        match self {
            Self::Import(to) => Outcome::Link((LinkKind::Import, from.to_owned(), to.clone())),
            Self::Package(to) => Outcome::Link((LinkKind::Package, from.to_owned(), to.clone())),
            Self::External => Outcome::External,
            Self::Builtin => Outcome::Builtin,
            Self::Unresolved => Outcome::Unresolved,
        }
    }
}

/// One resolution of (folder, specifier), good for every importer in the folder while none of its
/// keys has changed since `stamp` (IDX-06: memoised per directory, specifier and config
/// generation; a key changing is what moves the generation for the entries that read it).
struct Memo {
    stamp: u64,
    /// False when a tsconfig it read selects files by `include`, `exclude`, `files` or
    /// `references`: two files in one folder can then resolve differently, so it serves one file.
    shareable: bool,
    outcome: MemoOutcome,
    keys: Arc<[u32]>,
    ts: Option<Arc<str>>,
}

/// The tsconfig oxc_resolver picked for an importer (or why it could not), and the keys finding
/// it read.
#[derive(Clone)]
struct TsLookup {
    found: Result<Option<Arc<TsConfig>>, ResolveError>,
    keys: Arc<[u32]>,
    /// The part of `found` a resolution reads, as text: two lookups with the same `proj` resolve
    /// every specifier alike.
    proj: Arc<str>,
    /// Good for every file of its folder and extension that no tsconfig names.
    shared: bool,
}

/// What a resolution reads of the tsconfig it is given. With `TsconfigDiscovery::AutoStrict`,
/// oxc_resolver 11.25 (pinned) reads only `compilerOptions` after discovery: `paths` and `baseUrl`
/// (with the base they were declared against), `rootDirs`, `customConditions` and
/// `moduleSuffixes`. `allowJs`, `outDir` and `declarationDir`, the other options the replay
/// serves, only decide which tsconfig owns a file, which discovery has already settled, so they
/// are left out. Which file it came from, `files`,
/// `include`, `exclude` and `references` are left out for the same reason.
fn projection(found: &Result<Option<Arc<TsConfig>>, ResolveError>) -> Arc<str> {
    match found {
        Ok(Some(t)) => {
            let mut c = t.compiler_options.clone();
            c.allow_js = None;
            c.out_dir = None;
            c.declaration_dir = None;
            Arc::from(format!("{c:?}"))
        }
        Ok(None) => Arc::from("none"),
        Err(e) => Arc::from(format!("{e:?}")),
    }
}

/// How a served tsconfig selects the files it applies to, beyond what a folder and an extension
/// decide (oxc_resolver gates on both, and the memo key carries both).
#[derive(Default)]
struct Selection {
    /// A pattern that can tell two files of one folder and extension apart by something other than
    /// a literal name.
    opaque: bool,
    /// File names written out in `files`, `include` or `exclude`: those files, and only those,
    /// are treated differently.
    named: Vec<String>,
}

fn selection(served: &str) -> Selection {
    let mut sel = Selection::default();
    let Ok(serde_json::Value::Object(o)) = serde_json::from_str::<serde_json::Value>(served) else {
        return sel;
    };
    for key in ["files", "include", "exclude"] {
        let Some(v) = o.get(key) else { continue };
        let Some(list) = v.as_array() else {
            sel.opaque = true;
            continue;
        };
        for p in list {
            let Some(p) = p.as_str() else {
                sel.opaque = true;
                continue;
            };
            let seg = p.rsplit('/').next().unwrap_or("");
            if seg.contains(['*', '?', '{', '[', '!', '(']) {
                let by_ext = seg
                    .strip_prefix("*.")
                    .is_some_and(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric()));
                if seg != "*" && seg != "**" && !by_ext {
                    sel.opaque = true;
                }
            } else if seg.contains('.') {
                sel.named.push(seg.to_owned());
            }
        }
    }
    sel
}

/// One changed path and its new facts (`None`: gone).
pub type Change = (String, Option<Arc<BlobFacts>>);

pub fn resolve_options() -> ResolveOptions {
    ResolveOptions {
        extensions: [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".json"]
            .map(String::from)
            .to_vec(),
        // The TS ESM rule: "./x.js" names x.ts.
        extension_alias: vec![(
            ".js".into(),
            vec![".ts".into(), ".tsx".into(), ".js".into()],
        )],
        condition_names: ["types", "import", "require", "node", "default"]
            .map(String::from)
            .to_vec(),
        main_fields: vec!["types".into(), "module".into(), "main".into()],
        // Every file is an entry point here, so a file no tsconfig lists (excluded, or a .js file
        // without allowJs) gets no tsconfig, as tsserver does. Since 11.25, plain `Auto` hands
        // such a file the nearest tsconfig instead.
        tsconfig: Some(TsconfigDiscovery::AutoStrict),
        builtin_modules: true,
        ..ResolveOptions::default()
    }
}

pub struct Replay {
    fs: Arc<Mutex<FsState>>,
    resolver: ResolverGeneric<ReplayFs>,
    tree: HashMap<String, Arc<BlobFacts>>,
    refs: Vec<Option<Ref>>,
    free: Vec<usize>,
    by_file: FxHashMap<String, Vec<usize>>,
    /// The reverse index: key id -> the ids of the references waiting on it. A key is waited on
    /// by thousands of references, so the ids are `u32`, not `usize`.
    waiting: FxHashMap<u32, FxHashSet<u32>>,
    /// Folders and specifiers, interned for the memo.
    names: Strs,
    memo: FxHashMap<(u32, u32, u32), Memo>,
    /// (folder, extension) -> the tsconfig its files get, and the step it was found at.
    tsconfigs: FxHashMap<(u32, u32), (u64, TsLookup)>,
    /// The step (`tick`) at which each key id last changed.
    key_ver: Vec<u64>,
    tick: u64,
    /// Tsconfigs with an opaque file selection (see [`Selection`]).
    scoped: FxHashSet<String>,
    /// Tsconfig -> the file names it singles out, and how many tsconfigs single out each name.
    named_by: FxHashMap<String, Vec<String>>,
    named: FxHashMap<String, u32>,
    /// Package name -> the package.json paths declaring it.
    pkgs: FxHashMap<String, BTreeSet<String>>,
    /// Go, Python and PHP manifests (IDX-23).
    langs: LangIndex,
    counts: FxHashMap<Link, u32>,
    open_at: FxHashMap<Link, u64>,
    touched: FxHashMap<Link, bool>,
    /// References whose unresolved state may have changed this step: (importer, specifier) -> was
    /// unresolved before the step.
    unres_touched: FxHashMap<(String, String), bool>,
    /// Intervals closed so far; the writer drains them.
    pub closed: Vec<Interval>,
    /// Links opened so far, each with the step it opened at; the writer drains them.
    pub opened: Vec<(Link, u64)>,
    /// References that became unresolved (importer, specifier, line) and that stopped being
    /// unresolved (importer, specifier), with the step; the writer drains them (IDX-22).
    pub unresolved_opened: Vec<(String, String, u32, u64)>,
    pub unresolved_closed: Vec<(String, String, u64)>,
    pub stats: Stats,
    reverse: bool,
    /// Set while [`Replay::restore`] stages a tree: that is not a step, so it notes no events.
    restoring: bool,
}

impl Default for Replay {
    fn default() -> Self {
        Self::new(true)
    }
}

impl Replay {
    /// `reverse = false` is the research's ablation: every live reference is re-resolved on any
    /// step that changes a key.
    pub fn new(reverse: bool) -> Self {
        let fs = Arc::new(Mutex::new(FsState::default()));
        let resolver =
            ResolverGeneric::new_with_file_system(ReplayFs(Arc::clone(&fs)), resolve_options());
        Self {
            fs,
            resolver,
            tree: HashMap::new(),
            refs: Vec::new(),
            free: Vec::new(),
            by_file: FxHashMap::default(),
            waiting: FxHashMap::default(),
            names: Strs::default(),
            memo: FxHashMap::default(),
            tsconfigs: FxHashMap::default(),
            key_ver: Vec::new(),
            tick: 0,
            scoped: FxHashSet::default(),
            named_by: FxHashMap::default(),
            named: FxHashMap::default(),
            pkgs: FxHashMap::default(),
            langs: LangIndex::default(),
            counts: FxHashMap::default(),
            open_at: FxHashMap::default(),
            touched: FxHashMap::default(),
            unres_touched: FxHashMap::default(),
            closed: Vec::new(),
            opened: Vec::new(),
            unresolved_opened: Vec::new(),
            unresolved_closed: Vec::new(),
            stats: Stats::default(),
            reverse,
            restoring: false,
        }
    }

    /// Forgets the events not yet drained: after a rehydrate, what is open is already written.
    pub fn clear_events(&mut self) {
        self.closed.clear();
        self.opened.clear();
        self.unresolved_opened.clear();
        self.unresolved_closed.clear();
    }

    /// The links live after the last step.
    pub fn links(&self) -> BTreeSet<Link> {
        self.counts.keys().cloned().collect()
    }

    /// Open links and the step each opened at.
    pub fn open(&self) -> impl Iterator<Item = (&Link, u64)> {
        self.open_at.iter().map(|(l, s)| (l, *s))
    }

    pub fn tree(&self) -> &HashMap<String, Arc<BlobFacts>> {
        &self.tree
    }

    /// Live references by outcome: (links, external, builtin, unresolved).
    pub fn outcomes(&self) -> (usize, usize, usize, usize) {
        let mut n = (0, 0, 0, 0);
        for r in self.refs.iter().flatten() {
            match r.outcome {
                Outcome::Link(_) => n.0 += 1,
                Outcome::External => n.1 += 1,
                Outcome::Builtin => n.2 += 1,
                Outcome::Unresolved => n.3 += 1,
            }
        }
        n
    }

    pub fn apply(&mut self, changes: &[Change], seq: u64) {
        let started = std::time::Instant::now();
        self.stats.steps += 1;
        let pending = self.stage(changes);
        if pending.len() > 100_000 {
            tracing::warn!(
                seq,
                refs = pending.len(),
                "one step re-resolves many references"
            );
        }
        self.stats.max_in_step = self.stats.max_in_step.max(pending.len());
        // One cold start per importer: its references share the tsconfig and package.json reads.
        // ponytail: not per folder. A batch's references each take every key the batch has read,
        // so a folder-wide batch tied every memo entry to the whole folder and made each later hit
        // O(folder). Per-folder batching needs per-reference read logs from a shared cache first.
        let batches: Vec<Vec<usize>> = pending
            .chunk_by(|a, b| {
                self.refs[*a].as_ref().map(|r| &r.from) == self.refs[*b].as_ref().map(|r| &r.from)
            })
            .map(<[usize]>::to_vec)
            .collect();
        for batch in batches {
            self.resolve_batch(&batch);
        }
        self.settle_step(seq);
        self.stats.apply_ns += u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    }

    /// Takes `changes` into the tree, the file system and the references, and returns the live
    /// references to resolve again, sorted by importer then specifier. Resolves nothing.
    fn stage(&mut self, changes: &[Change]) -> Vec<usize> {
        let mut pending = self.stage_unordered(changes);
        pending.sort_by(|a, b| {
            let (x, y) = (self.refs[*a].as_ref(), self.refs[*b].as_ref());
            x.map(|r| (&r.from, &r.spec))
                .cmp(&y.map(|r| (&r.from, &r.spec)))
        });
        pending
    }

    /// [`Replay::stage`], with the references in no particular order.
    fn stage_unordered(&mut self, changes: &[Change]) -> Vec<usize> {
        let mut dirty: Vec<String> = Vec::new();
        // Tsconfigs whose served content changed, not their existence: only discovery reads it.
        let mut ts_dirty: Vec<String> = Vec::new();
        let mut pending: Vec<usize> = Vec::new();
        self.tick += 1;
        for (path, new) in changes {
            let old = self.tree.get(path).cloned();
            if match (&old, new) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
                (None, None) => true,
                _ => false,
            } {
                continue;
            }
            let Some((_, kind)) = extractor_for(path) else {
                continue;
            };
            match new {
                Some(f) => self.tree.insert(path.clone(), Arc::clone(f)),
                None => self.tree.remove(path),
            };
            let package = is_package_json(path);
            let manifest = kind.starts_with("manifest-");
            {
                let mut st = self.fs.lock().expect("not poisoned");
                let served: Option<Arc<str>> = new
                    .as_ref()
                    .filter(|_| manifest)
                    .map(|f| Arc::from(served_json(kind, f.facts(), package)));
                let changed = if old.is_some() != new.is_some() {
                    dirty.push(path.clone());
                    st.count_dirs(path, if new.is_some() { 1 } else { -1 }, &mut dirty);
                    true
                } else if manifest && st.files.get(path) != Some(&served) {
                    if self.reverse && !package && kind.starts_with("manifest-js") {
                        ts_dirty.push(path.clone());
                    } else {
                        dirty.push(path.clone());
                    }
                    true
                } else {
                    false
                };
                if changed && let Some(k) = lang_key(kind) {
                    dirty.push(k.to_owned());
                    self.langs
                        .update(path, kind, new.as_deref().map(BlobFacts::facts));
                }
                if manifest && !package && kind.starts_with("manifest-js") {
                    let sel = served.as_deref().map(selection).unwrap_or_default();
                    if sel.opaque {
                        self.scoped.insert(path.clone());
                    } else {
                        self.scoped.remove(path);
                    }
                    for n in self.named_by.remove(path).unwrap_or_default() {
                        if let Some(c) = self.named.get_mut(&n) {
                            *c -= 1;
                            if *c == 0 {
                                self.named.remove(&n);
                            }
                        }
                    }
                    if !sel.named.is_empty() {
                        for n in &sel.named {
                            *self.named.entry(n.clone()).or_default() += 1;
                        }
                        self.named_by.insert(path.clone(), sel.named);
                    }
                }
                if new.is_some() {
                    st.files.insert(path.clone(), served);
                } else {
                    st.files.remove(path);
                }
            }
            let (before, after) = (
                old.as_deref().map_or(&[][..], BlobFacts::facts),
                new.as_deref().map_or(&[][..], BlobFacts::facts),
            );
            if package {
                let (a, b) = (package_name(before), package_name(after));
                if a != b {
                    if let Some(a) = a {
                        self.pkgs.entry(a.clone()).or_default().remove(path);
                        self.relink(&a, &mut dirty);
                    }
                    if let Some(b) = b {
                        self.pkgs.entry(b.clone()).or_default().insert(path.clone());
                        self.relink(&b, &mut dirty);
                    }
                }
            } else if !manifest {
                let (a, b) = (specs(before), specs(after));
                for s in a.difference(&b) {
                    self.drop_ref(path, s);
                }
                for s in b.difference(&a) {
                    pending.push(self.add_ref(path, s));
                }
            }
        }
        if self.reverse {
            // A key nothing has logged has no id, no waiter and no memo entry to move.
            if !self.restoring {
                let st = self.fs.lock().expect("not poisoned");
                for k in &dirty {
                    let Some(id) = st.strs.get(k) else { continue };
                    if self.key_ver.len() <= id as usize {
                        self.key_ver.resize(st.strs.len(), 0);
                    }
                    self.key_ver[id as usize] = self.tick;
                    if let Some(w) = self.waiting.get(&id) {
                        pending.extend(w.iter().map(|r| *r as usize));
                    }
                }
                drop(st);
                self.retsconfig(&ts_dirty, &mut pending);
            }
        } else if !dirty.is_empty() {
            pending.extend((0..self.refs.len()).filter(|i| self.refs[*i].is_some()));
        }
        pending.sort_unstable();
        pending.dedup();
        pending.retain(|id| self.refs[*id].is_some());
        pending
    }

    /// The references waiting on a tsconfig in `changed` (served content only, not existence) that
    /// must resolve again. A resolution reads a tsconfig only through discovery, which the memo of
    /// (folder, extension) holds: a reference that took that shared tsconfig, whose file no
    /// tsconfig names, and whose folder's tsconfig still reads the same ([`TsLookup::proj`]) keeps
    /// its answer and also waits on what discovery reads now. The rest go to `pending`.
    fn retsconfig(&mut self, changed: &[String], pending: &mut Vec<usize>) {
        let mut waiters: Vec<u32> = Vec::new();
        {
            let st = self.fs.lock().expect("not poisoned");
            for k in changed {
                let Some(id) = st.strs.get(k) else { continue };
                if self.key_ver.len() <= id as usize {
                    self.key_ver.resize(st.strs.len(), 0);
                }
                self.key_ver[id as usize] = self.tick;
                if let Some(w) = self.waiting.get(&id) {
                    waiters.extend(w);
                }
            }
        }
        // In id order, so discovery interns new keys in the same order on every run.
        waiters.sort_unstable();
        waiters.dedup();
        for w in waiters {
            let id = w as usize;
            let Some(r) = self.refs[id].as_ref() else {
                continue;
            };
            let named = self
                .named
                .contains_key(r.from.rsplit('/').next().unwrap_or(&r.from));
            let Some(old) = r.ts.clone().filter(|_| !named) else {
                pending.push(id);
                continue;
            };
            let (dir, ext, from) = (r.dir, r.ext, r.from.clone());
            let t = self.find_tsconfig(dir, ext, &from, false);
            if !t.shared || t.proj != old {
                pending.push(id);
                continue;
            }
            let r = self.refs[id].as_ref().expect("live");
            let mut keys = r.keys.clone();
            keys.extend(t.keys.iter());
            keys.sort_unstable();
            keys.dedup();
            if keys != r.keys {
                let before = std::mem::take(&mut self.refs[id].as_mut().expect("live").keys);
                self.rewait(id, &before, &keys);
                self.refs[id].as_mut().expect("live").keys = keys;
            }
        }
    }

    /// Opens and closes intervals for the net effect of the step only.
    fn settle_step(&mut self, seq: u64) {
        for (link, was) in std::mem::take(&mut self.touched) {
            let is = self.counts.contains_key(&link);
            if was && !is {
                let from = self
                    .open_at
                    .remove(&link)
                    .expect("an open link has a start");
                self.closed.push(Interval {
                    link,
                    from,
                    to: seq,
                });
            } else if !was && is {
                self.open_at.insert(link.clone(), seq);
                self.opened.push((link, seq));
            }
        }
        let mut touched: Vec<_> = std::mem::take(&mut self.unres_touched)
            .into_iter()
            .collect();
        touched.sort();
        for ((from, spec), was) in touched {
            let is = self
                .find_ref(&from, &spec)
                .is_some_and(|r| r.outcome == Outcome::Unresolved);
            if was && !is {
                self.unresolved_closed.push((from, spec, seq));
            } else if !was && is {
                let line = self.tree.get(&from).map_or(0, |f| {
                    f.facts()
                        .iter()
                        .find_map(|x| match x {
                            Fact::Import { spec: s, span, .. } if *s == spec => {
                                Some(span.start_line)
                            }
                            _ => None,
                        })
                        .unwrap_or(0)
                });
                self.unresolved_opened.push((from, spec, line, seq));
            }
        }
    }

    fn find_ref(&self, from: &str, spec: &str) -> Option<&Ref> {
        self.by_file
            .get(from)?
            .iter()
            .filter_map(|i| self.refs[*i].as_ref())
            .find(|r| r.spec == spec)
    }

    /// Notes that a reference's unresolved state may change this step.
    fn touch_ref(&mut self, from: &str, spec: &str, was_unresolved: bool) {
        if self.restoring {
            return;
        }
        self.unres_touched
            .entry((from.to_owned(), spec.to_owned()))
            .or_insert(was_unresolved);
    }

    /// Each live reference's outcome and the reverse index, encoded. With the tree, that is
    /// everything [`Replay::restore`] needs to continue without resolving the tree again. Only the
    /// reverse-index replay keeps `waiting`, so only it has a snapshot.
    pub fn snapshot(&self) -> Vec<u8> {
        assert!(
            self.reverse,
            "the ablation keeps no reverse index to snapshot"
        );
        let st = self.fs.lock().expect("not poisoned");
        let mut strings = Interner::default();
        let mut position = vec![u32::MAX; self.refs.len()];
        let mut refs = Vec::new();
        for (id, r) in self.refs.iter().enumerate() {
            let Some(r) = r else { continue };
            position[id] = u32::try_from(refs.len()).expect("under 4G references");
            refs.push(SnapRef {
                from: strings.id(&r.from),
                spec: strings.id(&r.spec),
                outcome: match &r.outcome {
                    Outcome::Link((LinkKind::Import, _, to)) => SnapOutcome::Import(strings.id(to)),
                    Outcome::Link((LinkKind::Package, _, to)) => {
                        SnapOutcome::Package(strings.id(to))
                    }
                    Outcome::External => SnapOutcome::External,
                    Outcome::Builtin => SnapOutcome::Builtin,
                    Outcome::Unresolved => SnapOutcome::Unresolved,
                },
            });
        }
        let waiting = self
            .waiting
            .iter()
            .map(|(k, ids)| {
                (
                    strings.id(st.strs.name(*k)),
                    ids.iter().map(|i| position[*i as usize]).collect(),
                )
            })
            .collect();
        postcard::to_stdvec(&Snapshot {
            strings: strings.list,
            refs,
            waiting,
        })
        .expect("a snapshot always encodes")
    }

    /// The replay at step `at` over `tree` (every live path and its facts), with the outcomes and
    /// reverse index of a [`Replay::snapshot`] taken at that step instead of resolving every
    /// reference. Every link opens at `at`, with no event left to drain: what is open there is
    /// already written. `None` when the bytes don't decode or don't hold
    /// exactly the tree's references: the caller replays the tree instead.
    pub fn restore(tree: &[Change], at: u64, snapshot: &[u8]) -> Option<Self> {
        let snap: Snapshot = postcard::from_bytes(snapshot).ok()?;
        let n = snap.refs.len();
        let s = |i: u32| snap.strings.get(i as usize).map(String::as_str);
        // A restored reference's id is its position in the snapshot, so the reverse index and each
        // reference's keys are built from the snapshot alone, on two threads, while this one
        // stages the tree. Ids only name references: what a step resolves, and in what order,
        // comes from (importer, specifier).
        let keys: Vec<&str> = snap
            .waiting
            .iter()
            .map(|(k, _)| s(*k))
            .collect::<Option<_>>()?;
        if snap
            .waiting
            .iter()
            .flat_map(|(_, ps)| ps)
            .any(|p| *p as usize >= n)
        {
            return None;
        }
        std::thread::scope(|scope| {
            // The keys get their ids here, off the staging thread; the same ids name them in the
            // reverse index and in each reference's list.
            let keyed = scope.spawn(|| {
                let mut strs = Strs::default();
                let ids: Vec<u32> = keys.iter().map(|k| strs.intern(k)).collect();
                std::thread::scope(|inner| {
                    let waiting = inner.spawn(|| {
                        let mut w: FxHashMap<u32, FxHashSet<u32>> =
                            FxHashMap::with_capacity_and_hasher(ids.len(), Default::default());
                        for (key, (_, ps)) in ids.iter().zip(&snap.waiting) {
                            w.insert(*key, ps.iter().copied().collect());
                        }
                        w
                    });
                    let mut count = vec![0usize; n];
                    for p in snap.waiting.iter().flat_map(|(_, ps)| ps) {
                        count[*p as usize] += 1;
                    }
                    let mut v: Vec<Vec<u32>> = count.into_iter().map(Vec::with_capacity).collect();
                    for (key, (_, ps)) in ids.iter().zip(&snap.waiting) {
                        for p in ps {
                            v[*p as usize].push(*key);
                        }
                    }
                    for keys in &mut v {
                        keys.sort_unstable();
                    }
                    (strs, waiting.join().expect("no panic"), v)
                })
            });
            let saved = scope.spawn(|| {
                let mut saved: FxHashMap<(&str, &str), usize> =
                    FxHashMap::with_capacity_and_hasher(n, Default::default());
                for (p, r) in snap.refs.iter().enumerate() {
                    saved.insert((s(r.from)?, s(r.spec)?), p);
                }
                (saved.len() == n).then_some(saved)
            });
            let mut replay = Self::new(true);
            // Restoring is not a step: what is open at `at` is already written, so no events.
            replay.restoring = true;
            let pending = replay.stage_unordered(tree);
            replay.restoring = false;
            let restored = saved
                .join()
                .expect("no panic")
                .and_then(|saved| replay.restore_refs(pending, &saved, &snap));
            let (strs, waiting, per_ref) = keyed.join().expect("no panic");
            restored?;
            replay.fs.lock().expect("not poisoned").strs = strs;
            replay.waiting = waiting;
            for (r, keys) in replay.refs.iter_mut().zip(per_ref) {
                r.as_mut()?.keys = keys;
            }
            replay.open_at = replay.counts.keys().map(|l| (l.clone(), at)).collect();
            Some(replay)
        })
    }

    /// Gives each staged reference the id and outcome it has in `snap`, whose references by
    /// (importer, specifier) are `saved`. `None` when they aren't exactly the snapshot's.
    fn restore_refs(
        &mut self,
        pending: Vec<usize>,
        saved: &FxHashMap<(&str, &str), usize>,
        snap: &Snapshot,
    ) -> Option<()> {
        let n = snap.refs.len();
        let s = |i: u32| snap.strings.get(i as usize).map(String::as_str);
        if pending.len() != n || self.refs.len() != n {
            return None;
        }
        // Reference id -> snapshot position.
        let mut position = vec![usize::MAX; n];
        let mut refs: Vec<Option<Ref>> = (0..n).map(|_| None).collect();
        for id in pending {
            let mut r = self.refs[id].take()?;
            let p = *saved.get(&(r.from.as_str(), r.spec.as_str()))?;
            if refs[p].is_some() {
                return None;
            }
            let link =
                |kind, to: u32| Some(Outcome::Link((kind, r.from.clone(), s(to)?.to_owned())));
            r.outcome = match snap.refs[p].outcome {
                SnapOutcome::Import(to) => link(LinkKind::Import, to)?,
                SnapOutcome::Package(to) => link(LinkKind::Package, to)?,
                SnapOutcome::External => Outcome::External,
                SnapOutcome::Builtin => Outcome::Builtin,
                SnapOutcome::Unresolved => Outcome::Unresolved,
            };
            if let Outcome::Link(l) = &r.outcome {
                match self.counts.get_mut(l) {
                    Some(c) => *c += 1,
                    None => {
                        self.counts.insert(l.clone(), 1);
                    }
                }
            }
            position[id] = p;
            refs[p] = Some(r);
        }
        self.refs = refs;
        for ids in self.by_file.values_mut() {
            for id in ids {
                *id = position[*id];
            }
        }
        Some(())
    }

    /// Points `node_modules/<name>` at the package with the smallest manifest path.
    fn relink(&mut self, name: &str, dirty: &mut Vec<String>) {
        let link = format!("node_modules/{name}");
        let target = self
            .pkgs
            .get(name)
            .and_then(|s| s.first())
            .map(|p| p.rsplit_once('/').map_or("", |(d, _)| d).to_owned());
        if target.is_none() {
            self.pkgs.remove(name);
        }
        let mut st = self.fs.lock().expect("not poisoned");
        if st.links.get(&link) == target.as_ref() {
            return;
        }
        dirty.push(link.clone());
        match target {
            Some(t) => {
                if st.links.insert(link.clone(), t).is_none() {
                    st.count_dirs(&link, 1, dirty);
                }
            }
            None => {
                st.links.remove(&link);
                st.count_dirs(&link, -1, dirty);
            }
        }
    }

    fn add_ref(&mut self, from: &str, spec: &str) -> usize {
        self.touch_ref(from, spec, false);
        let r = Ref {
            from: from.to_owned(),
            spec: spec.to_owned(),
            dir: self
                .names
                .intern(from.rsplit_once('/').map_or("", |(d, _)| d)),
            ext: self
                .names
                .intern(from.rsplit_once('.').map_or("", |(_, e)| e)),
            spec_id: self.names.intern(spec),
            outcome: Outcome::Unresolved,
            keys: Vec::new(),
            ts: None,
        };
        let id = match self.free.pop() {
            Some(i) => {
                self.refs[i] = Some(r);
                i
            }
            None => {
                self.refs.push(Some(r));
                self.refs.len() - 1
            }
        };
        self.by_file.entry(from.to_owned()).or_default().push(id);
        id
    }

    fn drop_ref(&mut self, from: &str, spec: &str) {
        let ids = self.by_file.get_mut(from).expect("a file with refs");
        let at = ids
            .iter()
            .position(|i| self.refs[*i].as_ref().is_some_and(|r| r.spec == spec))
            .expect("the ref exists");
        let id = ids.swap_remove(at);
        if ids.is_empty() {
            self.by_file.remove(from);
        }
        let r = self.refs[id].take().expect("live");
        self.touch_ref(from, spec, r.outcome == Outcome::Unresolved);
        self.unwait(id, &r.keys);
        if let Outcome::Link(l) = r.outcome {
            self.bump(l, -1);
        }
        self.free.push(id);
    }

    /// Moves reference `id` in the reverse index from the sorted keys `old` to the sorted `new`,
    /// touching only the keys that differ.
    fn rewait(&mut self, id: usize, old: &[u32], new: &[u32]) {
        let (mut i, mut j) = (0, 0);
        while i < old.len() || j < new.len() {
            match (old.get(i), new.get(j)) {
                (Some(a), Some(b)) if a == b => (i, j) = (i + 1, j + 1),
                (_, Some(b)) if old.get(i).is_none_or(|a| a > b) => {
                    self.waiting.entry(*b).or_default().insert(id as u32);
                    j += 1;
                }
                (Some(a), _) => {
                    self.unwait(id, std::slice::from_ref(a));
                    i += 1;
                }
                (None, _) => unreachable!("the loop runs while either has keys"),
            }
        }
    }

    fn unwait(&mut self, id: usize, keys: &[u32]) {
        for k in keys {
            if let Some(w) = self.waiting.get_mut(k) {
                w.remove(&(id as u32));
                if w.is_empty() {
                    self.waiting.remove(k);
                }
            }
        }
    }

    /// Resolves references of one importer. The resolver starts cold, so the file system log holds
    /// every path the batch read; a reference's keys are everything logged up to and including its
    /// own resolution, since it may have used what an earlier one in the batch loaded into the cache.
    /// That is a superset of what it depends on, which keeps the replay exact.
    ///
    /// A TypeScript reference whose (folder, specifier) was resolved already, and whose keys have
    /// not changed since, takes that answer and keys: the memo (IDX-06).
    fn resolve_batch(&mut self, ids: &[usize]) {
        let mut started = false;
        let mut seen: Vec<u32> = Vec::new();
        let mut seen_set: FxHashSet<u32> = FxHashSet::default();
        // The importer's tsconfig, found once for the batch: (folder, extension) -> the tsconfig.
        let mut tsconfig: Option<TsLookup> = None;
        for &id in ids {
            let r = self.refs[id].as_ref().expect("live");
            let kind = extractor_for(&r.from).map_or("", |(_, k)| k);
            let ts = kind.starts_with("ts-imports");
            let memo_key = (r.dir, r.ext, r.spec_id);
            // A file a tsconfig names is not like the rest of its folder.
            let named = ts
                && self
                    .named
                    .contains_key(r.from.rsplit('/').next().unwrap_or(&r.from));
            if ts
                && !named
                && self.reverse
                && let Some(m) = self.memo.get(&memo_key)
                && m.shareable
                && self.fresh(m.stamp, &m.keys)
            {
                let (outcome, keys, ts) = (
                    m.outcome.for_importer(&r.from),
                    Arc::clone(&m.keys),
                    m.ts.clone(),
                );
                self.stats.memo_hits += 1;
                self.settle(id, outcome, &keys, ts);
                continue;
            }
            if !started {
                started = true;
                self.resolver.clear_cache();
                self.fs.lock().expect("not poisoned").log = Some(Vec::new());
            }
            let lang = (!ts).then(|| {
                let mut st = self.fs.lock().expect("not poisoned");
                self.langs.resolve(kind, &mut st, &r.from, &r.spec)
            });
            let res = match lang {
                Some(_) => None,
                None => {
                    let ts = match &tsconfig {
                        Some(t) => t,
                        None => {
                            let (dir, ext, from) = (r.dir, r.ext, r.from.clone());
                            tsconfig.insert(self.find_tsconfig(dir, ext, &from, named))
                        }
                    };
                    for k in ts.keys.iter() {
                        if seen_set.insert(*k) {
                            seen.push(*k);
                        }
                    }
                    let r = self.refs[id].as_ref().expect("live");
                    let abs = to_abs(&r.from);
                    // What `resolve_file` does once it has found the tsconfig.
                    Some(match &ts.found {
                        Ok(found) => self.resolver.resolve_with_context(
                            abs.parent().expect("a file has a folder"),
                            &r.spec,
                            found.as_deref(),
                            &mut oxc_resolver::ResolveContext::default(),
                        ),
                        Err(e) => Err(e.clone()),
                    })
                }
            };
            let ts_proj = tsconfig
                .as_ref()
                .filter(|t| lang.is_none() && t.shared)
                .map(|t| Arc::clone(&t.proj));
            let r = self.refs[id].as_ref().expect("live");
            let mut st = self.fs.lock().expect("not poisoned");
            for k in st.log.as_mut().expect("recording").drain(..) {
                if seen_set.insert(k) {
                    seen.push(k);
                }
            }
            let mut keys = seen.clone();
            let outcome = match (lang, res) {
                (Some(o), _) => o,
                (None, Some(res)) => {
                    let (o, extra) = outcome(&r.from, &r.spec, res, &self.pkgs);
                    if let Some(k) = extra {
                        keys.push(st.strs.intern(&k));
                    }
                    o
                }
                (None, None) => Outcome::Unresolved,
            };
            keys.sort_unstable();
            keys.dedup();
            if ts && !named && self.reverse {
                let shareable = !keys.iter().any(|k| self.scoped.contains(st.strs.name(*k)));
                self.memo.insert(
                    memo_key,
                    Memo {
                        stamp: self.tick,
                        shareable,
                        outcome: MemoOutcome::of(&outcome),
                        keys: Arc::from(keys.as_slice()),
                        ts: ts_proj.clone(),
                    },
                );
            }
            drop(st);
            self.stats.resolutions += 1;
            self.settle(id, outcome, &keys, ts_proj);
        }
        if started {
            self.fs.lock().expect("not poisoned").log = None;
        }
    }

    /// Whether nothing in `keys` has changed since `stamp`.
    fn fresh(&self, stamp: u64, keys: &[u32]) -> bool {
        keys.iter()
            .all(|k| self.key_ver.get(*k as usize).is_none_or(|v| *v <= stamp))
    }

    /// The tsconfig oxc_resolver picks for a file of folder `dir` with extension `ext` (`from`, or
    /// any other such file that no tsconfig names), and the keys finding it read. Found on a cold
    /// resolver, as `resolve_file` would, or taken from the memo of (folder, extension), which
    /// holds while none of its keys has changed: oxc picks a tsconfig by folder, extension, and the
    /// `include`, `exclude`, `files` and `references` that `scoped` and `named` already keep out
    /// of the resolution memo.
    fn find_tsconfig(&mut self, dir: u32, ext: u32, from: &str, named: bool) -> TsLookup {
        let key = (dir, ext);
        let share = !named && self.reverse;
        if share
            && let Some((stamp, t)) = self.tsconfigs.get(&key)
            && self.fresh(*stamp, &t.keys)
        {
            return t.clone();
        }
        self.resolver.clear_cache();
        let before = self
            .fs
            .lock()
            .expect("not poisoned")
            .log
            .replace(Vec::new());
        let found = self.resolver.find_tsconfig(to_abs(from));
        let mut st = self.fs.lock().expect("not poisoned");
        let mut keys = std::mem::replace(&mut st.log, before).expect("recording");
        keys.sort_unstable();
        keys.dedup();
        let shared = share && !keys.iter().any(|k| self.scoped.contains(st.strs.name(*k)));
        let t = TsLookup {
            proj: projection(&found),
            found,
            keys: Arc::from(keys),
            shared,
        };
        if shared {
            self.tsconfigs.insert(key, (self.tick, t.clone()));
        }
        t
    }

    fn settle(&mut self, id: usize, outcome: Outcome, keys: &[u32], ts: Option<Arc<str>>) {
        let mut r = self.refs[id].take().expect("live");
        r.ts = ts;
        if self.reverse && r.keys != keys {
            self.rewait(id, &r.keys, keys);
            r.keys = keys.to_vec();
        }
        if outcome != r.outcome {
            self.touch_ref(&r.from, &r.spec, r.outcome == Outcome::Unresolved);
            if let Outcome::Link(l) = &r.outcome {
                self.bump(l.clone(), -1);
            }
            if let Outcome::Link(l) = &outcome {
                self.bump(l.clone(), 1);
            }
            r.outcome = outcome;
        }
        self.refs[id] = Some(r);
    }

    fn bump(&mut self, link: Link, d: i32) {
        let n = self.counts.get(&link).copied().unwrap_or(0);
        self.touched.entry(link.clone()).or_insert(n > 0);
        let m = n.checked_add_signed(d).expect("counts balance");
        if m == 0 {
            self.counts.remove(&link);
        } else {
            self.counts.insert(link, m);
        }
    }
}

/// Bump when what a snapshot means changes: the resolve options, how keys are recorded, or the
/// encoding. A snapshot of another version is not restored.
pub const SNAPSHOT_VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct Snapshot {
    /// Every path, specifier and key once; the rest are indexes into it.
    strings: Vec<String>,
    refs: Vec<SnapRef>,
    /// The reverse index: each key and the positions in `refs` waiting on it.
    waiting: Vec<(u32, Vec<u32>)>,
}

#[derive(Serialize, Deserialize)]
struct SnapRef {
    from: u32,
    spec: u32,
    outcome: SnapOutcome,
}

/// An [`Outcome`] without its link's source, which is the reference's.
#[derive(Serialize, Deserialize)]
enum SnapOutcome {
    Import(u32),
    Package(u32),
    External,
    Builtin,
    Unresolved,
}

#[derive(Default)]
struct Interner<'a> {
    ids: HashMap<&'a str, u32>,
    list: Vec<String>,
}

impl<'a> Interner<'a> {
    fn id(&mut self, s: &'a str) -> u32 {
        *self.ids.entry(s).or_insert_with(|| {
            self.list.push(s.to_owned());
            u32::try_from(self.list.len() - 1).expect("under 4G strings")
        })
    }
}

fn specs(facts: &[Fact]) -> BTreeSet<&str> {
    facts
        .iter()
        .filter_map(|f| match f {
            Fact::Import { spec, .. } => Some(spec.as_str()),
            _ => None,
        })
        .collect()
}

/// The `name` of a package.json, if it is a usable package name.
fn package_name(facts: &[Fact]) -> Option<String> {
    let v = facts.iter().find_map(|f| match f {
        Fact::Manifest { field, value } if field == "name" => Some(value),
        _ => None,
    })?;
    let name: String = serde_json::from_str(v).ok()?;
    valid_package_name(&name).then_some(name)
}

/// Rejects names that would turn `node_modules/<name>` into a path elsewhere.
fn valid_package_name(n: &str) -> bool {
    let parts: Vec<&str> = n.split('/').collect();
    let ok = |p: &str| !p.is_empty() && p != "." && p != ".." && !p.contains('\\');
    match parts.as_slice() {
        [one] => ok(one) && !one.starts_with('@'),
        [scope, one] => scope.starts_with('@') && ok(&scope[1..]) && ok(one),
        _ => false,
    }
}

/// The package a bare specifier names: `@scope/pkg/sub` -> `@scope/pkg`.
fn bare_name(spec: &str) -> Option<&str> {
    if spec.starts_with(['.', '/', '#']) || spec.contains(':') {
        return None;
    }
    let mut it = spec.match_indices('/');
    let end = if spec.starts_with('@') {
        it.nth(1).map_or(spec.len(), |(i, _)| i)
    } else {
        it.next().map_or(spec.len(), |(i, _)| i)
    };
    Some(&spec[..end])
}

fn outcome(
    from: &str,
    spec: &str,
    res: Result<oxc_resolver::Resolution, ResolveError>,
    pkgs: &FxHashMap<String, BTreeSet<String>>,
) -> (Outcome, Option<String>) {
    match res {
        Ok(r) => (
            match to_rel(r.path()) {
                Some(t) => Outcome::Link((LinkKind::Import, from.to_owned(), t)),
                None => Outcome::Unresolved,
            },
            None,
        ),
        Err(ResolveError::Builtin { .. } | ResolveError::Ignored(_)) => (Outcome::Builtin, None),
        Err(_) => match bare_name(spec) {
            // The key it also waits on: the package's link in node_modules.
            Some(name) => (
                match pkgs.get(name).and_then(|s| s.first()) {
                    Some(p) => Outcome::Link((LinkKind::Package, from.to_owned(), p.clone())),
                    None => Outcome::External,
                },
                Some(format!("node_modules/{name}")),
            ),
            None => (Outcome::Unresolved, None),
        },
    }
}

/// The links of one tree computed from nothing: the oracle the replay is checked against. It shares
/// the file system and the resolution rule with the replay, and none of its incremental state.
pub fn from_scratch(tree: &HashMap<String, Arc<BlobFacts>>) -> BTreeSet<Link> {
    let mut st = FsState::default();
    let mut pkgs: FxHashMap<String, BTreeSet<String>> = FxHashMap::default();
    let mut langs = LangIndex::default();
    let mut scratch = Vec::new();
    for (path, f) in tree {
        let Some((_, kind)) = extractor_for(path) else {
            continue;
        };
        let package = is_package_json(path);
        if lang_key(kind).is_some() {
            langs.update(path, kind, Some(f.facts()));
        }
        let served = kind
            .starts_with("manifest-")
            .then(|| Arc::from(served_json(kind, f.facts(), package)));
        st.files.insert(path.clone(), served);
        st.count_dirs(path, 1, &mut scratch);
        if package && let Some(n) = package_name(f.facts()) {
            pkgs.entry(n).or_default().insert(path.clone());
        }
    }
    for (name, paths) in &pkgs {
        let first = paths.first().expect("non-empty");
        let link = format!("node_modules/{name}");
        st.links.insert(
            link.clone(),
            first.rsplit_once('/').map_or("", |(d, _)| d).to_owned(),
        );
        st.count_dirs(&link, 1, &mut scratch);
    }
    let fs = Arc::new(Mutex::new(st));
    let resolver =
        ResolverGeneric::new_with_file_system(ReplayFs(Arc::clone(&fs)), resolve_options());
    let mut out = BTreeSet::new();
    for (path, f) in tree {
        let Some(kind) = extractor_for(path)
            .map(|(_, k)| k)
            .filter(|k| !k.starts_with("manifest-"))
        else {
            continue;
        };
        for spec in specs(f.facts()) {
            let o = if kind.starts_with("ts-imports") {
                let res = resolver.resolve_file(to_abs(path), spec);
                outcome(path, spec, res, &pkgs).0
            } else {
                langs.resolve(kind, &mut fs.lock().expect("not poisoned"), path, spec)
            };
            if let Outcome::Link(l) = o {
                out.insert(l);
            }
        }
    }
    out
}

/// What the replay's file system serves for a manifest: package.json and tsconfig as their
/// resolution fields (phase 0), other manifests as the object of their facts.
fn served_json(kind: &str, facts: &[Fact], package: bool) -> String {
    if kind.starts_with("manifest-js") {
        return resolution_json(facts, package);
    }
    let mut o = serde_json::Map::new();
    for f in facts {
        if let Fact::Manifest { field, value } = f {
            o.insert(field.clone(), serde_json::Value::String(value.clone()));
        }
    }
    serde_json::Value::Object(o).to_string()
}
