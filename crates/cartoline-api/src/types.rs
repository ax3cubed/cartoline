//! Every type that crosses the HTTP wire. snake_case everywhere (ruling R5).
//!
//! These replace `lib/model.ts` and the shapes in `lib/workspace.ts`; the TypeScript is generated
//! from them into `lib/api/types.gen.ts`. Renames from the TypeScript are listed in
//! docs/research/phase0.md under INT-01.

use std::collections::BTreeMap;

use cartoline_core::{LinkId, NodeId, RepoId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A commit sha, a date (`YYYY-MM-DD` or RFC 3339), or `now`.
pub type At = String;
/// RFC 3339 timestamp.
pub type Timestamp = String;
/// A workspace id: 8 hex characters from the registry.
pub type WorkspaceId = String;

// ---------------------------------------------------------------- envelope and errors

/// Every JSON read returns this envelope.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Envelope<T> {
    /// Envelope version. Adding fields is free; removing one bumps it.
    pub schema: u32,
    /// The index generation the answer was read from (also in `Cartoline-Generation`).
    pub generation: u64,
    pub data: T,
    pub next_cursor: Option<String>,
    pub truncated: bool,
}

/// Every error response, whatever the status code.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ErrorBody {
    pub schema: u32,
    pub error: ApiError,
}

/// E1 on the wire: what, why and what to try.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ApiError {
    pub code: ErrorCode,
    pub what: String,
    pub why: String,
    #[serde(rename = "try")]
    pub action: String,
    pub details: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// 400: a malformed parameter or body.
    BadRequest,
    /// 401: the bearer token is missing or wrong.
    Unauthorized,
    /// 403: the Origin header doesn't match, or `Sec-Fetch-Site` is `cross-site`.
    ForbiddenOrigin,
    /// 403: the Host header isn't on the allow list (DNS rebinding).
    ForbiddenHost,
    /// 404.
    NotFound,
    /// 405: OPTIONS, or a method the route doesn't take. There is no CORS.
    MethodNotAllowed,
    /// 400: a node reference matches more than one node; `details.candidates` lists them.
    Ambiguous,
    /// 409: a job of that kind is already running.
    Conflict,
    /// 412: `If-Match` failed; the file changed on disk.
    PreconditionFailed,
    /// 413: a body over the limit.
    PayloadTooLarge,
    /// 415: a write without `Content-Type: application/json`.
    UnsupportedMediaType,
    /// 422: valid JSON, invalid request (a correction key that matches nothing).
    Unprocessable,
    /// 422: the answer is over the response cap; `try` names a narrower scope.
    TooLarge,
    /// 429: too many concurrent requests or Ask runs.
    TooManyRequests,
    /// 503: the index can't be read for another reason: it needs a migration or a rebuild.
    IndexUnavailable,
    /// 503: the index file is not an index or is damaged; `cartoline index --rebuild` fixes it.
    IndexDamaged,
    /// 503: a newer Cartoline wrote the index; upgrade this one to read it.
    IndexTooNew,
    /// 503: the query ran past its deadline.
    Timeout,
    /// 500. The body never carries SQL, a path outside the workspace or a stack trace.
    Internal,
}

impl ErrorCode {
    /// The HTTP status for this code. `--json` and MCP carry the code alone.
    ///
    /// Decided in the phase 2 review, and kept: `ambiguous` is 400 (the caller must name the node
    /// more precisely; `details.candidates` says how), `too_large` is 422 (the request is valid but
    /// its answer is over the cap; 413 is for the request body), and `timeout` is 503 with
    /// `Retry-After` (the server ran out of time, the request isn't wrong).
    pub fn status(self) -> u16 {
        match self {
            Self::BadRequest | Self::Ambiguous => 400,
            Self::Unauthorized => 401,
            Self::ForbiddenOrigin | Self::ForbiddenHost => 403,
            Self::NotFound => 404,
            Self::MethodNotAllowed => 405,
            Self::Conflict => 409,
            Self::PreconditionFailed => 412,
            Self::PayloadTooLarge => 413,
            Self::UnsupportedMediaType => 415,
            Self::Unprocessable | Self::TooLarge => 422,
            Self::TooManyRequests => 429,
            Self::Internal => 500,
            Self::IndexUnavailable | Self::IndexDamaged | Self::IndexTooNew | Self::Timeout => 503,
        }
    }
}

impl<T> Envelope<T> {
    /// A first (or only) page.
    pub fn new(generation: u64, data: T) -> Self {
        Self {
            schema: crate::SCHEMA_VERSION,
            generation,
            data,
            next_cursor: None,
            truncated: false,
        }
    }
}

impl ApiError {
    pub fn new(code: ErrorCode, what: &str, why: &str, action: &str) -> Self {
        Self {
            code,
            what: what.into(),
            why: why.into(),
            action: action.into(),
            details: None,
        }
    }
}

impl From<ApiError> for ErrorBody {
    fn from(error: ApiError) -> Self {
        Self {
            schema: crate::SCHEMA_VERSION,
            error,
        }
    }
}

/// Page size when a read names none (F2, SRV-07).
pub const DEFAULT_LIMIT: u32 = 50;
/// The largest page any read returns.
pub const MAX_LIMIT: u32 = 1000;

/// Checks a `limit` parameter: absent means [`DEFAULT_LIMIT`]; 0 or over [`MAX_LIMIT`] is refused
/// rather than quietly changed.
pub fn page_limit(limit: Option<u32>) -> Result<u32, Box<ApiError>> {
    match limit {
        None => Ok(DEFAULT_LIMIT),
        Some(n @ 1..=MAX_LIMIT) => Ok(n),
        Some(_) => Err(Box::new(ApiError::new(
            ErrorCode::BadRequest,
            "limit is out of range",
            "a page holds 1 to 1,000 rows",
            "pass a limit from 1 to 1000, and follow next_cursor for more",
        ))),
    }
}

/// Common read parameters. Every read takes them; each route documents which it honours.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ReadParams {
    pub at: Option<At>,
    /// Default 50, maximum 1,000.
    pub limit: Option<u32>,
    pub cursor: Option<String>,
    /// Comma-separated optional parts, e.g. `summary,metrics`.
    pub include: Option<String>,
    /// An environment name (XS-09), for the reads that depend on one. Absent: the workspace's
    /// default, `default_environment` in the manifest, else `prod`, else the first.
    pub env: Option<String>,
}

// ---------------------------------------------------------------- meta and workspaces

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Version {
    pub version: String,
}

/// `GET /api/v1/meta` (A4).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Meta {
    pub version: String,
    pub format_version: u32,
    pub now: Timestamp,
    pub schema: u32,
}

/// `lib/model.ts` IndexState, with `needs-migrate` spelled `needs_migrate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexState {
    None,
    Current,
    Behind,
    Syncing,
    Rewritten,
    NeedsMigrate,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceSummary {
    pub id: WorkspaceId,
    pub name: String,
    pub path: String,
    pub demo: bool,
    pub repos: u32,
    pub services: u32,
    pub modules: u32,
    pub files: u32,
    pub commits: u32,
    pub state: IndexState,
    pub built_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Repo {
    pub id: RepoId,
    pub name: String,
    pub path: String,
    pub branch: String,
    pub indexed_commit: Option<String>,
    pub head: String,
    /// Commits behind, capped at 1,000.
    pub behind: u32,
    /// True when `behind` hit the cap; show it as "1000+".
    pub behind_capped: bool,
    /// Computed after the answer and cached; null on a first read (D1).
    pub dirty: Option<bool>,
    pub commits: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RepoBehind {
    pub repo: RepoId,
    pub name: String,
    pub behind: u32,
    pub behind_capped: bool,
}

/// What every read says about how current the index is (D1).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Freshness {
    pub state: IndexState,
    pub format_version: u32,
    pub built_at: Option<Timestamp>,
    /// Commits behind, summed over repos.
    pub behind: u32,
    pub repos: Vec<RepoBehind>,
    /// 0 to 1 while syncing.
    pub progress: Option<f32>,
    pub error: Option<Problem>,
}

/// A what, why and try triple inside a payload (not an HTTP error).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    pub what: String,
    pub why: String,
    #[serde(rename = "try")]
    pub action: String,
}

// ---------------------------------------------------------------- graph

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Workspace,
    Service,
    Module,
    File,
    Operation,
    Channel,
    Table,
    Entrypoint,
    Symbol,
    Owner,
    Concept,
}

/// Link kinds on every wire (ruling R28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    Imports,
    Calls,
    Http,
    Event,
    Db,
}

/// Level of detail of a graph slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lod {
    Workspace,
    Service,
    Module,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceLevel {
    /// 0.90 to 1.00: both ends anchored.
    Exact,
    /// 0.60 to 0.89.
    Likely,
    /// 0.30 to 0.59. Under 0.30 is stored but hidden by default.
    Guessed,
}

/// `lib/model.ts` Evidence kinds, `name-match` spelled `name_match`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    Parsed,
    Contract,
    NameMatch,
    Env,
    History,
    Model,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Evidence {
    pub kind: EvidenceKind,
    pub note: String,
    pub file: Option<String>,
    /// 1-based.
    pub line: Option<u32>,
}

/// The server sends `level`; clients never derive it from `score` (ruling R20).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Confidence {
    pub level: ConfidenceLevel,
    pub score: f32,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    Ts,
    Js,
    Go,
    Py,
    Php,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    /// Owning service; null for the workspace root.
    pub service: Option<NodeId>,
    pub path: String,
    pub summary: Option<String>,
    pub lang: Option<Lang>,
}

/// `lib/workspace.ts` Link: `type` becomes `kind`, and commits are given with their timeline step.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Link {
    pub id: LinkId,
    /// `from` depends on `to`.
    pub from: NodeId,
    pub to: NodeId,
    pub kind: LinkKind,
    pub added: CommitRef,
    pub removed: Option<CommitRef>,
    pub confidence: Confidence,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommitRef {
    pub sha: String,
    pub seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Commit {
    pub sha: String,
    pub seq: u64,
    /// Corrected time on the merged timeline.
    pub date: Timestamp,
    pub author: String,
    pub repo: RepoId,
    pub message: String,
}

/// `GET …/graph`: one level's nodes and links, columnar so 60k nodes and 200k links stay small.
/// Column `i` of every node array describes node `i`; links index into the node columns.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GraphSlice {
    pub lod: Lod,
    pub scope: Option<NodeId>,
    pub at: Option<CommitRef>,
    /// Set for `range=` requests: links live at any step in `[from, to)`.
    pub range: Option<[CommitRef; 2]>,
    pub nodes: NodeColumns,
    pub links: LinkColumns,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NodeColumns {
    pub id: Vec<NodeId>,
    pub kind: Vec<NodeKind>,
    pub name: Vec<String>,
    /// Index of the parent node in these columns, or -1.
    pub parent: Vec<i32>,
    /// Stored layout position (I2).
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub size: Vec<f32>,
    /// Number of children one level down, for the expand affordance.
    pub children: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LinkColumns {
    pub id: Vec<LinkId>,
    pub from: Vec<u32>,
    pub to: Vec<u32>,
    pub kind: Vec<LinkKind>,
    pub level: Vec<ConfidenceLevel>,
    pub score: Vec<f32>,
    /// A correction in `cartoline.overrides.yaml` decides this link (XS-12).
    pub corrected: Vec<bool>,
    /// How many file-level links this aggregated link stands for.
    pub weight: Vec<u32>,
    pub added_seq: Vec<u64>,
    /// -1 while the link is live.
    pub removed_seq: Vec<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct GraphParams {
    pub lod: Option<Lod>,
    pub scope: Option<NodeId>,
    pub at: Option<At>,
    /// `from..to`, two `at` values.
    pub range: Option<String>,
    pub min_confidence: Option<ConfidenceLevel>,
    /// Comma-separated link kinds.
    pub kinds: Option<String>,
    pub owner: Option<String>,
    pub repo: Option<RepoId>,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Metrics {
    pub links: u32,
    pub fan_in: u32,
    pub fan_out: u32,
    pub cross: u32,
    /// Links added or removed in the 90 days before `at`.
    pub churn: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NodeDetail {
    pub node: Node,
    pub metrics: Metrics,
    pub owners: Vec<String>,
    pub added: Option<CommitRef>,
    pub removed: Option<CommitRef>,
    /// AI-21. Only the app's node route fills it; MCP never carries it (F8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<NodeSummary>,
}

/// AI-21: what a model wrote about a service, module or file. Untrusted text (F8): render it as
/// text, always with the "Written by a model" chip and this provenance.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NodeSummary {
    pub text: String,
    /// "llama3.1:8b".
    pub model: String,
    /// The files it was written from.
    pub input_count: u32,
    pub written_at: Timestamp,
    /// Its inputs changed since; the text stays until the next run rewrites it.
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Base,
    Config,
    Contract,
    Correction,
    Overlay,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LinkDetail {
    pub link: Link,
    /// The layer whose answer the map shows. Null until precedence layers exist (XS-08 onwards).
    pub layer: Option<Layer>,
    /// What the passes found, when a correction changed this link (`layer` is `correction`).
    pub base: Option<LinkBase>,
    pub interval: Interval,
    /// The commit that opened the link, and the one that closed it (null while live).
    pub opened: Commit,
    pub closed: Option<Commit>,
    /// HTTP links: the call's method and route template.
    pub operation: Option<LinkOperation>,
    /// The code behind the link, by its role in it.
    pub evidence: EvidenceGroups,
    /// A link between the same two services that closed in the commit this one opened.
    pub replaced: Option<LinkId>,
    /// The entry of `cartoline.overrides.yaml` that decided this link, `c<position>-<fingerprint>`.
    pub correction_id: Option<String>,
    /// The environment `config` is for (`?env=`, else the default); null when the link doesn't
    /// depend on one (XS-09).
    pub env: Option<String>,
    /// Every environment the link holds in.
    pub envs: Vec<String>,
    /// How `env` resolves the call, in order: the key the call site reads, the value it has there
    /// and the host that value names.
    pub config: Vec<LinkConfig>,
}

/// A link's values before a correction (XS-12), for the inspector and for undo.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LinkBase {
    pub level: ConfidenceLevel,
    pub score: f32,
    /// The far end the passes found; null when it is unchanged.
    pub to: Option<NodeId>,
}

/// One step of the chain from a call site to a service: key, value, host (XS-09).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LinkConfig {
    /// `CATALOG_URL`.
    pub key: String,
    /// What the key is set to: a URL without userinfo, query or fragment, or `host[:port]`.
    pub value: String,
    /// The host in `value`: the column the inspector shows per environment.
    pub host: String,
    /// The file that sets it, repo-relative as the index sees paths; `cartoline.yaml` for a
    /// value set by hand.
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LinkOperation {
    /// Lower case: `get`.
    pub method: String,
    /// `/orders/{}`.
    pub template: String,
}

/// Evidence by role. Contract rows wait for contracts (XS-08).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct EvidenceGroups {
    pub contract: Vec<EvidenceSite>,
    pub caller: Vec<EvidenceSite>,
    pub handler: Vec<EvidenceSite>,
}

/// One place in a file that backs a link. `snippet` is repo text: show it as text, never markup.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EvidenceSite {
    pub file: String,
    /// 1-based.
    pub line: u32,
    pub end_line: u32,
    /// `literal`, `template` or `inferred`.
    pub kind: String,
    pub extractor: String,
    /// At most 5 lines and 400 characters, secrets masked; null when the repo can't be read.
    pub snippet: Option<String>,
}

/// One row of `…/nodes/{id}/ranking`: a file in the scope and how much depends on it (blast
/// radius), as `lib/workspace.ts` `ranking` computes it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RankedNode {
    pub node: Node,
    /// Live links into the file at `at`.
    pub used_by: u32,
    /// Live links out of it at `at`.
    pub uses: u32,
    /// `used_by` now minus `used_by` 90 days before `at`.
    pub delta: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Added,
    Removed,
}

/// One row of `…/nodes/{id}/changes`: a commit that added or removed a link touching the scope.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LinkChange {
    pub commit: Commit,
    pub link: Link,
    pub change: Change,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineageVia {
    /// The path first appeared, or a structure node's span began.
    Add,
    /// Moved with the same blob.
    RenameExact,
    /// Moved with similar content; `similarity` says how similar.
    RenameSimilar,
}

/// One row of `…/nodes/{id}/history` (board G10): a path the node had, and how it got it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Lineage {
    pub path: String,
    pub from: CommitRef,
    /// Null while the node still has this path.
    pub to: Option<CommitRef>,
    pub via: LineageVia,
    /// Percent of content kept, for `rename_similar`.
    pub similarity: Option<u8>,
}

/// `[from_seq, to_seq)` on the merged first-parent timeline.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Interval {
    pub from_seq: u64,
    pub to_seq: Option<u64>,
}

/// What a symbol is (XS-25).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Function,
    Method,
    Class,
    Type,
}

/// A definition of a file, as the focus view lists it (`GET …/nodes/{id}/symbols`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SymbolEntry {
    /// The symbol as a node: `parent` is its file, `path` the file's path at the date asked for.
    pub symbol: Node,
    pub kind: SymbolKind,
    /// The class a method belongs to.
    pub container: Option<String>,
    pub exported: bool,
    /// 1-based lines of the whole definition.
    pub start_line: u32,
    pub end_line: u32,
    /// The declaration's first characters on one line, secrets masked. Repo text: untrusted (F8).
    pub signature: String,
    /// A SCIP-style symbol: `cartoline <manager> <package> <version> <descriptor>`, with the
    /// file's first path as its namespace so a moved file keeps its symbols.
    pub moniker: String,
    /// Symbols that call it and symbols it calls, guesses left out.
    pub callers: u32,
    pub callees: u32,
}

/// Whether a file's hunks were mapped to symbols (XS-26). A file with no stored hunks is `unknown`,
/// never "no symbols touched": it can be unchanged text, binary, over the size cap, or indexed
/// before hunks were kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HunkStatus {
    Mapped,
    Unknown,
    /// More changed lines than the cap (5,000): the hunks are listed, not mapped.
    TooLarge,
}

// ---------------------------------------------------------------- the code viewer (SRV-08)

/// What a file diff is. `binary`, `lfs` and `too_large` come with no hunks (`/diff` answers them
/// with 200, so a commit's file list can say so); `unchanged` means the file didn't change at that
/// commit, and `last_change` says where it last did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiffStatus {
    Added,
    Deleted,
    Modified,
    Renamed,
    Unchanged,
    Binary,
    Lfs,
    TooLarge,
}

/// One side of a file diff: the path the file had, the commit that version came in with, and the
/// blob id (hex). Page its text with `…/source?node=<file>&commit=<commit.sha>`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DiffSide {
    pub path: String,
    pub commit: CommitRef,
    pub blob: String,
}

/// One group of changes with its context, as `git diff` prints it: `@@ -old_start,old_len
/// +new_start,new_len @@`, then each line with a ' ', '+' or '-' prefix.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DiffHunk {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    pub lines: Vec<String>,
    /// A line over 4 KB was cut.
    pub long_line: bool,
    /// The group alone is over the answer's cap, so this piece stops early and the next page
    /// (`next_cursor`) starts with the rest of it. The header numbers only the lines sent.
    pub truncated: bool,
}

/// `GET …/diff`: a file at a commit against its first parent, or against `base`. At most 5,000
/// lines and 256 KB an answer; `next_cursor` asks for the lines after, inside a group when one is
/// over the caps.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CodeDiff {
    pub file: NodeId,
    pub status: DiffStatus,
    pub old: Option<DiffSide>,
    pub new: Option<DiffSide>,
    /// Percent, for a move with an edit.
    pub similarity: Option<u32>,
    /// Lines added and removed over the whole diff, not only this page.
    pub added: u32,
    pub removed: u32,
    /// Line counts of each side, when its text was read.
    pub old_total: Option<u32>,
    pub new_total: Option<u32>,
    /// For `unchanged`: the commit the file last changed at, up to this one.
    pub last_change: Option<CommitRef>,
    pub hunks: Vec<DiffHunk>,
    pub next_cursor: Option<String>,
}

/// `GET …/commits/{sha}/files`: one file the commit changed, binary and moved files included.
/// `added` and `removed` are the stored hunks' line counts, null when none are stored (binary, over
/// 1 MB, an exact move, or indexed before hunks were kept).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangedFile {
    pub file: NodeId,
    pub path: String,
    pub old_path: Option<String>,
    pub change: FileChange,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

/// `GET …/nodes/{id}/versions`: one commit that changed a file, newest first.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileVersion {
    pub commit: Commit,
    pub path: String,
    pub old_path: Option<String>,
    pub change: FileChange,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

/// How a touched symbol changed: it is new, it is gone, or its lines changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SymbolChange {
    Added,
    Removed,
    Modified,
}

/// One hunk with the symbols it touches, on either side of the diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HunkRange {
    /// git's `@@ -old_start,old_len +new_start,new_len @@` numbers.
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    pub symbols: Vec<NodeId>,
}

/// A symbol a commit touched, with the lines changed inside it and not inside a symbol nested in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TouchedSymbol {
    pub symbol: NodeId,
    pub name: String,
    pub kind: SymbolKind,
    pub change: SymbolChange,
    /// Lines added and removed.
    pub added: u32,
    pub removed: u32,
}

/// A changed file of a commit and the symbols its hunks touch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileHunks {
    pub file: NodeId,
    pub path: String,
    pub status: HunkStatus,
    pub hunks: Vec<HunkRange>,
    pub symbols: Vec<TouchedSymbol>,
}

/// A symbol that depends on a touched one: it calls it, directly or through others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AffectedSymbol {
    /// A symbol id, or the file's id for code at the top of a file.
    pub symbol: NodeId,
    pub name: String,
    pub path: String,
    /// The weakest call on the best path that reaches it.
    pub level: ConfidenceLevel,
    /// Calls between it and a touched symbol (1 is a direct caller).
    pub depth: u32,
    /// The symbol it calls on that path.
    pub via: NodeId,
}

/// The totals the Impact view heads with: "46 symbols in 19 files across 3 services".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SymbolTotals {
    pub symbols: u32,
    pub files: u32,
    pub services: u32,
}

/// `GET …/commits/{sha}/symbols`: what a commit changed, by symbol, and what calls it (XS-26).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommitSymbols {
    pub commit: Commit,
    pub files: Vec<FileHunks>,
    /// Changed files with no stored hunks: not mapped, and not "touched nothing".
    pub unknown_files: u32,
    /// Symbols the hunks touch, and the files and services they are in.
    pub touched: SymbolTotals,
    /// Callers, direct and indirect, of the touched symbols, best level first.
    pub reach: Vec<AffectedSymbol>,
    /// Touched plus reached.
    pub total: SymbolTotals,
    /// Entrypoints (their ids) that start in a touched or reached file.
    pub entrypoints: Vec<String>,
    /// True when the reach walk was cut at its caps.
    pub truncated: bool,
}

/// `GET …/symbols/{id}`: the callers and callees of one symbol, grouped by file. The first three
/// files of each side are expanded; guessed calls are counted in `hidden_guessed` and listed only
/// with `include=guessed`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SymbolCalls {
    pub symbol: SymbolEntry,
    pub callers: Vec<FileGroup>,
    pub callees: Vec<FileGroup>,
    /// Callers and callees found by name alone that this answer leaves out.
    pub hidden_guessed: u32,
    /// True when the files that mention the symbol's name were too many to read all of them.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileGroup {
    pub file: NodeId,
    pub path: String,
    /// Distinct symbols of the file on this side.
    pub count: u32,
    /// Call sites they account for.
    pub calls: u32,
    /// The best level among them.
    pub level: ConfidenceLevel,
    /// True for the first three files; only those list their `symbols`.
    pub expanded: bool,
    pub symbols: Vec<CalledSymbol>,
}

/// A symbol on the other end of a call.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CalledSymbol {
    /// `NodeId` of the symbol; the file's top level (a call made outside any function) is the
    /// file's own node.
    pub id: NodeId,
    pub name: String,
    pub level: ConfidenceLevel,
    /// 1-based line of the first call site.
    pub line: u32,
    /// Call sites between the two symbols.
    pub calls: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Service,
    Module,
    File,
    Symbol,
    Concept,
    Operation,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchResult {
    pub id: NodeId,
    pub kind: SearchKind,
    pub name: String,
    pub path: String,
    pub service: Option<NodeId>,
}

/// `GET …/search`: the hits best first (bm25, then fan-in, then shorter paths), and when nothing
/// matched, the nearest name (board G05's "did you mean").
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchResults {
    pub results: Vec<SearchResult>,
    pub near: Option<SearchResult>,
}

/// `GET …/commits/{sha}/impact` (XS-21): what one commit did to the links, the entrypoints, the
/// contracts and the files, and where it sits on its first-parent line.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommitImpact {
    /// The message and author are repo text: untrusted, shown as plain text.
    pub commit: Commit,
    /// The commit before this one on its repo's first-parent line (on an overlay: the step before,
    /// or the merge base for the first).
    pub prev: Option<String>,
    /// The commit after it; none at the tip.
    pub next: Option<String>,
    /// Set when the commit belongs to an open branch overlay instead of the indexed branch.
    pub overlay: Option<OverlayPosition>,
    /// Links that opened at this commit (valid_from).
    pub added_links: Vec<Link>,
    /// Links that closed at it (valid_to).
    pub removed_links: Vec<Link>,
    /// How many of those join two services.
    pub cross_service: CrossServiceCounts,
    /// Entrypoints whose reach differs from the commit's first parent, largest change first.
    pub entrypoints: Vec<EntrypointReachDelta>,
    /// Contract versions created at this commit.
    pub contracts: Vec<CommitContractVersion>,
    /// Files the commit touched, with line counts from its hunks.
    pub files: Vec<CommitFile>,
    /// Links an overlay commit opened and closed, by path (an overlay holds no nodes).
    pub overlay_links: Vec<PathLinkChange>,
    /// Node ids that depend, directly or not, on what the commit touched.
    pub affected: Vec<NodeId>,
    /// A cap (files listed, entrypoints listed, the walk) cut one of the lists.
    pub truncated: bool,
}

/// Where a commit sits on a branch overlay.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OverlayPosition {
    /// The ref the overlay was made for. Untrusted text.
    pub reference: String,
    /// 1 for the first commit after the merge base.
    pub n: u32,
    /// Commits the overlay holds.
    pub steps: u32,
    /// The merge base's sha.
    pub base: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema)]
pub struct CrossServiceCounts {
    pub added: u32,
    pub removed: u32,
}

/// An entrypoint whose reach (what it reaches over live links) differs across a commit.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EntrypointReachDelta {
    pub id: String,
    pub kind: EntrypointKind,
    pub label: String,
    pub node: NodeId,
    /// Nodes reached at the first parent, and at the commit.
    pub before: u32,
    pub after: u32,
    /// Nodes reached now and not before, and the other way round.
    pub gained: u32,
    pub lost: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommitContractVersion {
    pub contract: String,
    pub title: String,
    /// The version's number within its contract, from 1.
    pub n: u32,
    pub changes: u32,
    pub breaking_count: u32,
    pub summary: String,
}

/// How a commit changed a file. `renamed` (moved, with or without an edit) comes from
/// `…/commits/{sha}/files` and `…/nodes/{id}/versions` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileChange {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// One file a commit touched. Lines come from the stored hunks; a file with none (binary, over
/// the size cap, or indexed before hunks were kept) says `counted: false` and counts 0.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommitFile {
    pub file: NodeId,
    pub path: String,
    pub change: FileChange,
    pub added: u32,
    pub removed: u32,
    pub counted: bool,
}

/// A link between two paths that an overlay commit opens or closes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PathLinkChange {
    /// `import` or `package`.
    pub kind: String,
    pub src: String,
    pub dst: String,
    /// True when the change opens it, false when it closes it.
    pub opened: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Bin {
    Day,
    Week,
    Month,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TimelineDensity {
    pub bin: Bin,
    /// The repos `by_repo` counts, in that order (board G04 stacks by repo).
    pub repos: Vec<RepoId>,
    pub bins: Vec<DensityBin>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DensityBin {
    pub start: Timestamp,
    pub commits: u32,
    pub links_added: u32,
    pub links_removed: u32,
    /// Commits per repo, in the order of `TimelineDensity.repos`; empty in a node's series.
    pub by_repo: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TimelineMarker {
    pub at: CommitRef,
    pub kind: MarkerKind,
    pub label: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarkerKind {
    Rename,
    Rewrite,
}

/// `POST …/impact` carries exactly one of these. A `ref` refreshes that branch overlay (IDX-24);
/// nothing else writes, and the working tree is never written to the index.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImpactRequest {
    pub paths: Option<Vec<String>>,
    #[serde(rename = "ref")]
    pub git_ref: Option<String>,
    pub working_tree: Option<bool>,
    pub since: Option<String>,
}

/// What depends on the changed nodes, directly or not. A node's level is the weakest link on its
/// strongest path from a changed node.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ImpactResult {
    /// The nodes the input named or changed.
    pub changed: Vec<NodeId>,
    pub exact: Vec<NodeId>,
    pub likely: Vec<NodeId>,
    pub guessed: Vec<NodeId>,
    /// The services the affected nodes belong to.
    pub services: Vec<NodeId>,
    /// The way each affected node is reached, nearest first within a level: at most 1,000 per
    /// level, so a longer list has a path for its first 1,000 only.
    pub routes: Vec<ImpactRoute>,
    /// Changed paths that name no indexed file (new or untracked files, ignored ones): the first
    /// 50. Nothing depends on them yet.
    pub unmatched: Vec<String>,
    /// A resource cap (50k visited nodes, depth 12, 5 s) stopped the walk.
    pub truncated: bool,
}

/// The chain of links from a changed node to an affected one.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ImpactRoute {
    pub node: NodeId,
    pub level: ConfidenceLevel,
    /// The changed node first, then each dependent on the way, the affected node last.
    pub path: Vec<NodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathDirection {
    /// Each hop goes from a node to what it depends on.
    Forward,
    /// Each hop goes from a node to what depends on it.
    Backward,
    /// Hops in both directions.
    Mixed,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PathResult {
    pub hops: Vec<Link>,
    /// A path's level is its weakest hop.
    pub level: ConfidenceLevel,
    pub direction: PathDirection,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Reach {
    pub nodes: Vec<NodeId>,
    pub links: Vec<LinkId>,
    /// A resource cap stopped the walk.
    pub truncated: bool,
}

// ---------------------------------------------------------------- views (A1-A5, S4, S5)

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Options,
    Head,
    Trace,
    Event,
    /// A gRPC method (XS-18): `/pkg.Service/Method`.
    Rpc,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Caller {
    pub node: NodeId,
    pub confidence: Confidence,
}

/// Whether the code agrees with the spec about an operation (XS-08 drift).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OperationStatus {
    /// A parsed route serves it.
    Sync,
    /// The spec lists it and no route serves it.
    SpecOnly,
}

/// An operation of a spec. `id` is `o<row>`, not a node.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Operation {
    pub id: NodeId,
    pub method: Method,
    /// With the spec's base path, as the spec writes it: `/v1/orders/{id}`.
    pub path: String,
    pub operation_id: Option<String>,
    /// From the spec: untrusted text (F8), at most 200 characters.
    pub summary: Option<String>,
    pub status: OperationStatus,
    pub handler: Option<NodeId>,
    pub callers: Vec<Caller>,
    /// For an event operation (an AsyncAPI channel, XS-16): the files that publish to the channel
    /// and the files that subscribe to it, with how sure the best event link of each is.
    #[serde(default)]
    pub publishers: Vec<Caller>,
    #[serde(default)]
    pub subscribers: Vec<Caller>,
}

/// A route of a service that has a spec, which no spec lists.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UndocumentedRoute {
    pub method: Method,
    /// The route's template: `/orders/{}`.
    pub path: String,
    /// The file that serves it.
    pub handler: NodeId,
}

/// The four counts of the Contracts view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContractCounts {
    pub operations: u32,
    pub sync: u32,
    pub spec_only: u32,
    pub undocumented: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpecKind {
    Openapi,
    Events,
    Proto,
}

/// `lib/model.ts` Spec. Served from `…/contracts`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Contract {
    pub id: String,
    pub name: String,
    pub file: String,
    pub kind: SpecKind,
    pub service: NodeId,
    pub operations: Vec<Operation>,
    /// The service's undocumented routes, on its first spec.
    pub undocumented: Vec<UndocumentedRoute>,
    pub counts: ContractCounts,
}

/// A spec's history (XS-19): one row per distinct spec along first-parent history, oldest first.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContractVersion {
    /// 1 for the first spec the file had.
    pub n: u32,
    /// The commit where this spec came to be.
    pub commit: Commit,
    /// Hex SHA-256 of the canonical operations and schemas.
    pub spec_hash: String,
    /// Changes from the version before; 0 for v1.
    pub changes: u32,
    /// How many of them are breaking; `breaking` lists the first 200.
    pub breaking_count: u32,
    /// Built from the diff, never by a model. Untrusted text (names from the spec).
    pub summary: String,
    pub breaking: Vec<BreakingChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BreakingChange {
    /// `operation_removed`, `field_removed`, `type_narrowed`, ...
    pub kind: String,
    /// `get /orders/{id}` or `Order.status`.
    pub subject: String,
    pub summary: String,
    /// Who called the operation in the commit before the change; empty for a schema change.
    pub callers: Vec<Caller>,
}

/// One change of a diff, breaking or not.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SpecChange {
    pub kind: String,
    pub subject: String,
    pub breaking: bool,
    pub summary: String,
}

/// `…/contracts/{id}/diff`: every change between two versions, recomputed on request.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContractDiff {
    pub from: u32,
    pub to: u32,
    /// The spec reads other files; the diff is of the root file alone.
    pub approximate: bool,
    pub changes: Vec<SpecChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntrypointKind {
    Http,
    Event,
    /// A cron config, a k8s CronJob or a scheduler registration.
    Job,
    /// A package's `bin`, a Go `main` package.
    Cli,
    /// A package's entry files.
    Export,
    /// A file-system route.
    Ui,
}

/// What starts work in a service (XS-20). `id` is not a node.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Entrypoint {
    pub id: String,
    pub kind: EntrypointKind,
    pub label: String,
    /// The file it starts in.
    pub node: NodeId,
    pub service: Option<NodeId>,
    /// Links into it, and declared clients.
    pub consumers: u32,
    /// Nodes it reaches ("Symbols reached"), counted on the links at the date.
    pub reach: u32,
    /// Schema mismatches of an HTTP entrypoint's handler at the last run (XS-29); 0 at a past date.
    pub schema_mismatch: u32,
}

/// `GET …/entrypoints/counts`: the numbers the Entrypoints view's heading and filters show, so the
/// list can be paged without counting it on the client.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EntrypointCounts {
    pub total: u32,
    /// Services that have at least one entrypoint.
    pub services: u32,
    pub kinds: Vec<KindCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KindCount {
    pub kind: EntrypointKind,
    pub count: u32,
}

/// Who calls an entrypoint: a link into its operation or channel, or a client the manifest
/// declares. Corrections and declared clients carry `overridden`, the view's "override" chip.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Consumer {
    /// The calling file; none for a declared client.
    pub node: Option<NodeId>,
    pub link: Option<LinkId>,
    /// A declared client's name: untrusted text (F8).
    pub name: Option<String>,
    pub level: ConfidenceLevel,
    pub overridden: bool,
}

/// The nodes an entrypoint reaches in one service.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ServiceReach {
    pub service: NodeId,
    pub nodes: u32,
}

/// What an entrypoint reaches over the links valid at the date, by service, biggest first.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReachSummary {
    pub nodes: u32,
    pub services: Vec<ServiceReach>,
    /// A bound (64 hops, 50,000 nodes) stopped the walk.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EntrypointDetail {
    pub entrypoint: Entrypoint,
    pub consumers: Vec<Consumer>,
    pub reach: ReachSummary,
    /// Where the handler's response type disagrees with the spec, at the last run (XS-29); empty
    /// at a past date and where the type can't be read.
    pub mismatches: Vec<SchemaMismatch>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SchemaMismatchKind {
    /// The handler still returns a field the spec's history removed.
    Removed,
    /// The handler returns a field the spec's schema never had.
    Extra,
    /// The spec requires a field the handler's type doesn't have.
    Missing,
}

/// A code site that reads a field off the typed response of an operation's client call.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FieldCaller {
    /// The file that reads it.
    pub node: NodeId,
    pub line: u32,
    /// The function around the read: untrusted text (F8); empty at the top of a file.
    pub symbol: String,
}

/// A handler's response type against the spec's response schema (XS-29), read from source text:
/// the level is always `likely`. `callers` is filled for a `removed` field.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SchemaMismatch {
    /// The spec schema the field belongs to.
    pub schema: String,
    /// The field, dotted from the response schema when nested: untrusted text (F8).
    pub field: String,
    pub kind: SchemaMismatchKind,
    pub level: ConfidenceLevel,
    pub detail: String,
    /// The handler's file.
    pub node: NodeId,
    /// The handler function: untrusted text (F8).
    pub handler: String,
    pub callers: Vec<FieldCaller>,
}

/// A named idea and what carries it in each layer (XS-28). Names are repo text: untrusted, at
/// most 100 characters.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Concept {
    /// The normalised name (`credit-note`), or two joined by `~` for a proposal to merge them.
    pub id: String,
    pub name: String,
    /// One line, model-written (AI-21); empty until then.
    pub summary: String,
    /// The distinct nodes of the members.
    pub nodes: Vec<NodeId>,
    /// The service most members are in; empty when none is.
    pub domain: String,
    pub members: Vec<ConceptMember>,
    pub status: ConceptStatus,
    /// What the overrides file says about it, when it says anything.
    pub decision: Option<ConceptDecisionKind>,
}

/// Where a concept is carried.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ConceptLayer {
    /// A schema of a spec.
    Contract,
    /// A table.
    Data,
    /// A topic or queue.
    Event,
    /// An exported class or type.
    Code,
    /// A document.
    Docs,
}

/// How a member joined its concept. `overridden` is a decision of the overrides file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConceptLevel {
    /// The name is the concept's, as written.
    Exact,
    /// The name matches after singular, suffix or topic-stem rules, or by field overlap.
    Likely,
    Overridden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConceptStatus {
    Settled,
    /// Two near matches that conflict: a decision is asked for.
    NeedsDecision,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ConceptMember {
    pub layer: ConceptLayer,
    /// What the member is, from repo text: `schema Invoice`, `table invoices`. Untrusted.
    pub how: String,
    /// The name as written. Untrusted.
    pub name: String,
    pub node: NodeId,
    pub level: ConceptLevel,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CoverageRow {
    pub id: String,
    pub label: String,
    pub done: u32,
    pub total: u32,
    /// In percent: the manifest's `coverage.targets`, else the default; none for `handlers`.
    pub target: Option<f32>,
    /// The reason that affects the most rows.
    pub gap: Option<Problem>,
    /// Every reason, most rows first (XS-14).
    pub gaps: Vec<GapGroup>,
}

/// The unresolved rows of one reason (XS-14). `reason` can carry repo text: untrusted text (F8).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GapGroup {
    pub reason: String,
    pub rows: u32,
}

/// A reference that didn't resolve (IDX-22). `text` is the raw specifier: untrusted text (F8),
/// shown as text only.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Unresolved {
    pub file: NodeId,
    /// The file's path now, repo-prefixed as node paths are.
    pub path: String,
    pub line: u32,
    pub text: String,
    pub reason: String,
}

/// One index run (IDX-22): when it ran, the binary that wrote it, and its coverage totals. The
/// totals are absent on a run that stopped before its end.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IndexRun {
    pub id: u32,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    pub writer_version: String,
    pub files_total: Option<u32>,
    pub files_parsed: Option<u32>,
    pub imports_total: Option<u32>,
    pub imports_resolved: Option<u32>,
}

/// An extractor the index holds facts from (IDX-21), with the live files it read.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExtractorInfo {
    pub name: String,
    /// The newest version that wrote facts.
    pub version: String,
    pub files: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OwnerKind {
    Team,
    Person,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Owner {
    pub id: String,
    pub name: String,
    pub kind: OwnerKind,
    pub patterns: Vec<String>,
    pub nodes: u32,
}

/// An architecture rule of cartoline.yaml with what it finds now (XS-22).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Rule {
    /// The rule's name, which the baseline and violations use.
    pub id: String,
    /// `forbid` or `no_cycles`.
    pub kind: String,
    /// `error` fails `cartoline check`; `warn` and `info` only print.
    pub severity: String,
    /// The rule's `reason`: untrusted text from the repo (F8).
    pub description: String,
    /// Violations that hold now, baselined ones included.
    pub violations: u32,
    pub baselined: u32,
}

/// A link a rule forbids, in the natural keys of cartoline.baseline.json. It carries the link's
/// intervals, so whether a commit passes is a lookup.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RuleViolation {
    pub rule: String,
    pub severity: String,
    /// The link kind: `import`, `package`, `http`, `event` or `db`.
    pub kind: String,
    /// `service:path`; untrusted text.
    pub from: String,
    pub to: String,
    pub op: Option<String>,
    pub level: Option<ConfidenceLevel>,
    pub baselined: bool,
    /// It holds at the newest commit.
    pub live: bool,
    /// The steps it held over: from, and to (none while it still holds).
    pub intervals: Vec<(u32, Option<u32>)>,
}

/// One commit of the merged timeline and what the rules say of it (`GET …/rules/commits`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RuleCommit {
    pub commit: Commit,
    /// Error-severity violations, not baselined, that held after the commit: what fails
    /// `cartoline check` there.
    pub failing: u32,
    /// Every violation that held after the commit, baselined ones and warnings included.
    pub violations: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Service {
    pub id: NodeId,
    pub name: String,
    pub repo: RepoId,
    pub paths: Vec<String>,
    pub domain: Option<String>,
    pub tags: Vec<String>,
    /// A workspace package with no deployable marker (C6).
    pub library: bool,
    /// The C6 rule that found it: `manifest`, `scope`, `backstage`, `pnpm`, `npm-workspaces`,
    /// `go.work`, `nx`, `cargo`, `composer` or `repo` (board S04).
    pub detected_by: Option<String>,
    /// The file that rule read, repository-relative: `cartoline.yaml`, a catalog or workspace file,
    /// or a package's own manifest; none for `repo` (board S04's "Detected from").
    pub detect_source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Environment {
    pub name: String,
    /// The workspace's default: `default_environment`, else `prod`, else the first.
    pub is_default: bool,
    /// Key to value, as of the newest commit: only values that classify as locators (XS-10).
    pub values: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Adapter {
    pub name: String,
    pub version: String,
    pub kind: AdapterKind,
    pub allowed: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdapterKind {
    BuiltIn,
    Query,
    Subprocess,
}

// ---------------------------------------------------------------- writes

/// H3's four verbs (ruling R6).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CorrectionAction {
    Remove,
    Retarget,
    Set,
    Add,
}

/// A link named by people-readable parts (ruling R28: the nested key object).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LinkKey {
    pub kind: LinkKind,
    pub from: String,
    pub to: Option<String>,
    pub op: Option<String>,
    pub topic: Option<String>,
    pub table: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Correction {
    pub id: String,
    pub action: CorrectionAction,
    pub key: LinkKey,
    pub to: Option<String>,
    pub confidence: Option<ConfidenceLevel>,
    pub reason: String,
    pub by: String,
    pub at: Timestamp,
    /// The correction no longer matches any link.
    pub stale: bool,
}

/// `POST …/corrections`, and MCP `correct`. `reason` is 1 to 500 characters.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CorrectionRequest {
    pub action: CorrectionAction,
    pub key: LinkKey,
    pub to: Option<String>,
    pub confidence: Option<ConfidenceLevel>,
    pub reason: String,
    #[serde(default)]
    pub dry_run: bool,
}

/// What a write to a committed file did, or would do.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileDiff {
    pub file: String,
    pub diff: String,
    pub applied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConceptDecisionKind {
    KeepSeparate,
    SameConcept,
}

/// A decision about a concept (XS-28, ruling N7), written to the `concepts:` section of
/// `cartoline.overrides.yaml`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptDecision {
    pub decision: ConceptDecisionKind,
    /// Why, for the next reader: data only, 1 to 500 characters.
    pub reason: String,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ConfigFile {
    /// Compare with `If-Match` on `PUT`.
    pub etag: String,
    pub yaml: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigWrite {
    pub yaml: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutoSync {
    Background,
    Never,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtractorSetting {
    pub name: String,
    pub version: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexingSettings {
    pub extractors: Vec<ExtractorSetting>,
    pub auto_sync: AutoSync,
    pub hooks: bool,
    pub hourly_fetch: bool,
}

/// A fixed enum: nothing else can be started over HTTP.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Sync,
    Rebuild,
    /// AI-21: the summaries job. Started by `POST /w/{ws}/summaries`, not by `/jobs`.
    Summarize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobRequest {
    pub kind: JobKind,
    pub repo: Option<RepoId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Actor {
    App,
    Cli,
    Mcp,
    Hook,
    Background,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Job {
    pub id: String,
    pub ws: WorkspaceId,
    pub kind: JobKind,
    pub by: Actor,
    pub state: JobState,
    pub started_at: Timestamp,
    pub took_ms: Option<u64>,
    pub error: Option<Problem>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    Index,
    Sync,
    Correction,
    Warning,
}

/// One row of the activity list (FE-16), kept in the workspace's ask.db. `text` and `detail` hold
/// repo and author names, which are untrusted: the app renders them as text. Never file contents.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ActivityItem {
    /// `<workspace>:<row>`.
    pub id: String,
    pub ws: WorkspaceId,
    pub at: Timestamp,
    pub kind: ActivityKind,
    /// "billing-service synced to 3e0d7a2 · 3 commits by Tom Ellery and Jon Reyes", at most 120
    /// characters.
    pub text: String,
    /// Who ran it and which version: "Indexed by the background sync · cartoline 0.4.0".
    pub detail: String,
    /// The app view the row opens, as a path and hash.
    pub href: String,
    pub unread: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ActivityRead {
    /// Marks these read; empty marks everything read.
    pub ids: Vec<String>,
}

/// `GET /api/v1/fs/list`: names and three flags only (ruling R25). The list reads only the folder
/// asked for, never inside a child, so listing home can't raise macOS privacy prompts for Desktop,
/// Documents or Downloads; the flags are null (unknown) and a folder is read when it is opened.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FsEntry {
    pub name: String,
    pub is_repo: Option<bool>,
    pub has_workspace_file: Option<bool>,
    pub has_children: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoverRequest {
    pub path: String,
    pub workspace_file: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FolderResult {
    Repo,
    Scope,
    Skipped,
}

/// One row of the C1 and C2 resolution table.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DiscoveredFolder {
    pub folder: String,
    pub name: String,
    pub result: FolderResult,
    pub repo: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Discovery {
    pub folders: Vec<DiscoveredFolder>,
    pub services: Vec<Service>,
    /// From a measured rate, not a guess.
    pub estimate_s: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateWorkspace {
    pub path: String,
    pub workspace_file: Option<String>,
    pub name: Option<String>,
    /// Also write `cartoline.yaml` in the workspace folder (C7); never overwrites one.
    #[serde(default)]
    pub manifest: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CreatedWorkspace {
    pub workspace: WorkspaceSummary,
    pub job_id: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Contrast {
    Standard,
    More,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    Follow,
    Reduce,
    Full,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Hues {
    Default,
    Safe,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Comfortable,
    Compact,
}

/// `lib/model.ts` AppearanceSettings. `size` is a percentage: 90, 100, 115 or 130.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Appearance {
    pub theme: Theme,
    pub contrast: Contrast,
    pub motion: Motion,
    pub hues: Hues,
    pub size: u16,
    pub density: Density,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskPlacement {
    Panel,
    Page,
}

/// Preferences moved to the server by ruling R1.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prefs {
    pub appearance: Appearance,
    pub keymap: BTreeMap<String, String>,
    pub pins: Vec<NodeId>,
    pub sidebar_open: bool,
    pub ask_placement: AskPlacement,
}

/// The app's defaults (`lib/theme.ts` DEFAULT_APPEARANCE), served before anything is saved.
impl Default for Prefs {
    fn default() -> Self {
        Self {
            appearance: Appearance {
                theme: Theme::Dark,
                contrast: Contrast::Standard,
                motion: Motion::Follow,
                hues: Hues::Default,
                size: 100,
                density: Density::Comfortable,
            },
            keymap: BTreeMap::new(),
            pins: Vec::new(),
            sidebar_open: true,
            ask_placement: AskPlacement::Panel,
        }
    }
}

// ---------------------------------------------------------------- MCP and agents

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum McpToolName {
    Status,
    Find,
    Describe,
    Neighbors,
    Path,
    Impact,
    Sync,
    Correct,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Write,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct McpTool {
    pub name: McpToolName,
    pub summary: String,
    pub access: Access,
    /// One of the five Ask registers.
    pub ask: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AgentStatus {
    pub id: String,
    pub name: String,
    pub detected: bool,
    pub installed: bool,
    pub config_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentInstall {
    pub agent: String,
    #[serde(default)]
    pub shared: bool,
}

// ---------------------------------------------------------------- Ask and providers

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunRequest {
    pub question: String,
    pub at: Option<At>,
    pub thread_id: Option<String>,
    /// Node ids picked with @.
    #[serde(default)]
    pub mentions: Vec<NodeId>,
    #[serde(default)]
    pub ultra: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AskCommand {
    pub name: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ToolCall {
    pub call_id: String,
    pub tool: McpToolName,
    pub args: Value,
    pub rows: u32,
    pub handles: Vec<String>,
    pub ms: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Citation {
    pub handle: String,
    pub node: Option<NodeId>,
    pub link: Option<LinkId>,
    pub commit: Option<String>,
    pub checked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Sentence {
    pub p: u32,
    pub text: String,
    pub cites: Vec<String>,
}

/// A sentence the citation checker took out of an answer (AI-12). The answer carries none of
/// these; the retrieval inspector keeps them so a removal can be debugged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemovedSentence {
    pub text: String,
    /// The rule it failed, in words.
    pub why: String,
    /// The citations it carried, each with the reason it was dropped. Empty for a sentence that
    /// cited nothing, and on a turn stored before this was kept.
    #[serde(default)]
    pub cites: Vec<DroppedCitation>,
}

/// A citation dropped with the sentence that relied on it, for the answer's removal notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DroppedCitation {
    /// The handle as the model wrote it (`e3`); it may name no row of the turn.
    pub handle: String,
    /// Why it was dropped, worded to follow "but": "that citation is not in this turn's results",
    /// "the sentence names X, which no cited handle stands for".
    pub why: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AskTurn {
    pub id: String,
    pub question: String,
    pub at: Option<At>,
    pub answer: Vec<Sentence>,
    pub tool_calls: Vec<ToolCall>,
    pub citations: Vec<Citation>,
    pub model: Option<String>,
    pub fact_hash: String,
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub created_at: Timestamp,
    pub turns: Vec<AskTurn>,
}

/// What became of one row the turn reached (AI-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HandleOutcome {
    /// The answer cites it.
    Cited,
    /// It had a handle but did not fit the budget, so the model never saw it.
    Dropped,
    /// The model saw it and the answer did not cite it.
    Context,
    /// The model saw it, but its label was cut to the length cap.
    Cut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContextHandleKind {
    Node,
    Link,
    Commit,
    Operation,
}

/// One row of the evidence table, with how it got there and what became of it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContextHandle {
    pub handle: String,
    pub kind: ContextHandleKind,
    pub id: String,
    pub label: String,
    /// The interval in which the object is true, in ms.
    pub from: i64,
    pub to: Option<i64>,
    pub outcome: HandleOutcome,
    /// The tool that returned it, `pagerank` when the Ultra packer added it, or `engine` for a row the
    /// graph engine linked itself.
    pub reached_by: Option<String>,
    /// The packer's score; only for a row it added.
    pub score: Option<f64>,
}

/// One block of the prompt's findings, as the model saw it. Repo text: show it as text.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContextBlock {
    /// The handle the block carries; none for the question.
    pub handle: Option<String>,
    pub label: String,
    /// The block as sent, inside its delimiters, with the nonce replaced by `NONCE`.
    pub text: String,
    pub tokens: u32,
}

/// A tool definition the model was given.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContextTool {
    pub name: String,
    pub description: String,
}

/// A message as sent, rebuilt from the stored parts; the nonce is `NONCE`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContextMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContextTokens {
    /// The estimate of what the first request held.
    pub estimated: u32,
    /// What the provider said that request took, when it said.
    pub reported: Option<u32>,
}

/// The retrieval inspector (AI-17): what a turn's model was given and what became of each row.
/// Stored with the turn when it ran, so it reads the same later.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TurnContext {
    pub system: String,
    pub tools: Vec<ContextTool>,
    pub handles: Vec<ContextHandle>,
    pub blocks: Vec<ContextBlock>,
    pub messages: Vec<ContextMessage>,
    /// The token budget the findings were packed to; 0 when no model ran.
    pub budget: u32,
    pub tokens: ContextTokens,
    /// Rows the packer or the budget left out, and rows past the handle cap.
    pub left_out: u32,
    pub ultra: bool,
    /// The handles the packer ranked from.
    pub seeds: Vec<String>,
    pub usage: Option<Usage>,
    /// The sentences the checker removed from the answer, with why. Empty on a turn stored before
    /// removal existed.
    #[serde(default)]
    pub removed: Vec<RemovedSentence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Usage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub cached_tokens: u32,
    pub cache_write_tokens: u32,
    /// Dollars, only when the registry entry has prices (AI-14).
    pub cost_usd: Option<f64>,
    /// The provider is local: show "local", not money.
    pub local: bool,
}

/// `claude_cli` and `codex_cli` are the user's installed `claude` and `codex` commands, run as
/// text-only models.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Openai,
    Anthropic,
    Gemini,
    Ollama,
    OpenaiCompatible,
    ClaudeCli,
    CodexCli,
}

/// Where a key comes from; `cli` means no key: an installed agent uses the sign-in the user made
/// in a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    Env,
    Keychain,
    File,
    None,
    Cli,
}

/// An installed agent's state. `needs_update`: installed, but a flag or feature Cartoline relies on
/// to keep it tool-less is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CliState {
    Ready,
    NotInstalled,
    NotLoggedIn,
    NeedsUpdate,
}

/// What Cartoline found for an installed agent. Never a path, an email or an organisation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CliStatus {
    pub state: CliState,
    /// What `--version` printed, cut to the version itself.
    pub version: Option<String>,
    /// What to do next, in words: a command to run in a terminal, or why an update is needed.
    pub hint: Option<String>,
}

/// A key is write-only: the browser learns `key_saved` and nothing else (G4).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: Option<String>,
    pub key_saved: bool,
    /// Where the key comes from. `env` means set by the environment and locked.
    pub key_source: KeySource,
    pub models: Vec<String>,
    pub local: bool,
    /// The key comes from the environment, so the app can't change it.
    pub locked: bool,
    /// Set for an installed agent (`claude_cli`, `codex_cli`) only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli: Option<CliStatus>,
}

/// The only request bodies with a `base_url`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderWrite {
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: Option<String>,
}

/// The only request body with a key.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyWrite {
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProviderTest {
    pub ok: bool,
    pub models: Vec<String>,
    pub ms: u32,
    pub error: Option<Problem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub provider: String,
    pub model: String,
    /// Index into low, medium, high, xhigh, max.
    pub tier: u8,
    pub ultra: bool,
    /// The ids the composer's picker lists; at most 6.
    pub models: Vec<String>,
}

/// One key found in the browser's old `localStorage`, for `POST /api/v1/ai/migrate`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyMigration {
    pub provider: String,
    pub key: String,
}

/// The only body that carries several keys. Nothing comes back but provider ids.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MigrateKeys {
    pub keys: Vec<KeyMigration>,
}

/// What a migration saved and what it left, by provider id.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Migrated {
    pub saved: Vec<String>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Privacy {
    /// Refuse every non-loopback provider for Ask and summaries (AI-20), in the policy itself.
    pub local_only: bool,
    pub summaries: bool,
    /// A host the user has seen the off-machine notice for; remembered next to the settings.
    #[serde(default)]
    pub acknowledge: Option<String>,
}

/// What `GET /api/v1/ai/privacy` reports: the settings and two facts the server computed.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PrivacyStatus {
    pub local_only: bool,
    pub summaries: bool,
    /// The index and the MCP server accept only loopback connections. Always true (SRV-05).
    pub index_loopback_only: bool,
    /// The selected provider is not on this machine and has a key, so Ask would send text out.
    pub ask_leaves_machine: bool,
    /// The host that would receive code-derived text; absent when nothing would leave.
    pub host: Option<String>,
    /// The one-time notice for `host` hasn't been acknowledged yet.
    pub needs_notice: bool,
}
