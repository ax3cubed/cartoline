// Generated from crates/cartoline-api (INT-01) by pnpm gen:types. Do not edit.

/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ActivityKind".
 */
export type ActivityKind = "index" | "sync" | "correction" | "warning";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "AdapterKind".
 */
export type AdapterKind = "built_in" | "query" | "subprocess";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConfidenceLevel".
 */
export type ConfidenceLevel = "exact" | "likely" | "guessed";
/**
 * A node: workspace, service, module, file, operation, channel, table, entrypoint, symbol.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "NodeId".
 */
export type NodeId = string;
/**
 * How a commit changed a file. `renamed` (moved, with or without an edit) comes from
 * `…/commits/{sha}/files` and `…/nodes/{id}/versions` only.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "FileChange".
 */
export type FileChange = "added" | "modified" | "deleted" | "renamed";
/**
 * What a file diff is. `binary`, `lfs` and `too_large` come with no hunks (`/diff` answers them
 * with 200, so a commit's file list can say so); `unchanged` means the file didn't change at that
 * commit, and `last_change` says where it last did.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "DiffStatus".
 */
export type DiffStatus = "added" | "deleted" | "modified" | "renamed" | "unchanged" | "binary" | "lfs" | "too_large";
/**
 * A repository in a workspace: its canonical path's registry key.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RepoId".
 */
export type RepoId = string;
/**
 * `lib/model.ts` Evidence kinds, `name-match` spelled `name_match`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "EvidenceKind".
 */
export type EvidenceKind = "parsed" | "contract" | "name_match" | "env" | "history" | "model";
/**
 * A link between two nodes.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkId".
 */
export type LinkId = string;
/**
 * Link kinds on every wire (ruling R28).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkKind".
 */
export type LinkKind = "imports" | "calls" | "http" | "event" | "db";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "EntrypointKind".
 */
export type EntrypointKind = ("http" | "event") | "job" | "cli" | "export" | "ui";
/**
 * Whether a file's hunks were mapped to symbols (XS-26). A file with no stored hunks is `unknown`,
 * never "no symbols touched": it can be unchanged text, binary, over the size cap, or indexed
 * before hunks were kept.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "HunkStatus".
 */
export type HunkStatus = ("mapped" | "unknown") | "too_large";
/**
 * How a touched symbol changed: it is new, it is gone, or its lines changed.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SymbolChange".
 */
export type SymbolChange = "added" | "removed" | "modified";
/**
 * What a symbol is (XS-25).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SymbolKind".
 */
export type SymbolKind = "function" | "method" | "class" | "type";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConceptDecisionKind".
 */
export type ConceptDecisionKind = "keep_separate" | "same_concept";
/**
 * Where a concept is carried.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConceptLayer".
 */
export type ConceptLayer = "contract" | "data" | "event" | "code" | "docs";
/**
 * How a member joined its concept. `overridden` is a decision of the overrides file.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConceptLevel".
 */
export type ConceptLevel = "overridden" | "exact" | "likely";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConceptStatus".
 */
export type ConceptStatus = "settled" | "needs_decision";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SpecKind".
 */
export type SpecKind = "openapi" | "events" | "proto";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Method".
 */
export type Method = ("GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS" | "HEAD" | "TRACE" | "EVENT") | "RPC";
/**
 * Whether the code agrees with the spec about an operation (XS-08 drift).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "OperationStatus".
 */
export type OperationStatus = "sync" | "spec-only";
/**
 * H3's four verbs (ruling R6).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CorrectionAction".
 */
export type CorrectionAction = "remove" | "retarget" | "set" | "add";
/**
 * `lib/model.ts` IndexState, with `needs-migrate` spelled `needs_migrate`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "IndexState".
 */
export type IndexState = "none" | "current" | "behind" | "syncing" | "rewritten" | "needs_migrate" | "failed";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "FolderResult".
 */
export type FolderResult = "repo" | "scope" | "skipped";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SchemaMismatchKind".
 */
export type SchemaMismatchKind = "removed" | "extra" | "missing";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ErrorCode".
 */
export type ErrorCode =
  | "bad_request"
  | "unauthorized"
  | "forbidden_origin"
  | "forbidden_host"
  | "not_found"
  | "method_not_allowed"
  | "ambiguous"
  | "conflict"
  | "precondition_failed"
  | "payload_too_large"
  | "unsupported_media_type"
  | "unprocessable"
  | "too_large"
  | "too_many_requests"
  | "index_unavailable"
  | "index_damaged"
  | "index_too_new"
  | "timeout"
  | "internal";
/**
 * Level of detail of a graph slice.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Lod".
 */
export type Lod = "workspace" | "service" | "module" | "file";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "NodeKind".
 */
export type NodeKind =
  | "workspace"
  | "service"
  | "module"
  | "file"
  | "operation"
  | "channel"
  | "table"
  | "entrypoint"
  | "symbol"
  | "owner"
  | "concept";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "AutoSync".
 */
export type AutoSync = "background" | "never";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Actor".
 */
export type Actor = "app" | "cli" | "mcp" | "hook" | "background";
/**
 * A fixed enum: nothing else can be started over HTTP.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "JobKind".
 */
export type JobKind = ("sync" | "rebuild") | "summarize";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "JobState".
 */
export type JobState = "queued" | "running" | "done" | "failed" | "cancelled";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LineageVia".
 */
export type LineageVia = "add" | "rename_exact" | "rename_similar";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Change".
 */
export type Change = "added" | "removed";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Layer".
 */
export type Layer = "base" | "config" | "contract" | "correction" | "overlay";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Access".
 */
export type Access = "read" | "write";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "McpToolName".
 */
export type McpToolName = "status" | "find" | "describe" | "neighbors" | "path" | "impact" | "sync" | "correct";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Lang".
 */
export type Lang = "ts" | "js" | "go" | "py" | "php" | "other";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "OwnerKind".
 */
export type OwnerKind = "team" | "person";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "PathDirection".
 */
export type PathDirection = "forward" | "backward" | "mixed";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Contrast".
 */
export type Contrast = "standard" | "more";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Density".
 */
export type Density = "comfortable" | "compact";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Hues".
 */
export type Hues = "default" | "safe";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Motion".
 */
export type Motion = "follow" | "reduce" | "full";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Theme".
 */
export type Theme = "system" | "light" | "dark";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "AskPlacement".
 */
export type AskPlacement = "panel" | "page";
/**
 * An installed agent's state. `needs_update`: installed, but a flag or feature Cartoline relies on
 * to keep it tool-less is missing.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CliState".
 */
export type CliState = "ready" | "not_installed" | "not_logged_in" | "needs_update";
/**
 * Where a key comes from; `cli` means no key: an installed agent uses the sign-in the user made
 * in a terminal.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "KeySource".
 */
export type KeySource = "env" | "keychain" | "file" | "none" | "cli";
/**
 * `claude_cli` and `codex_cli` are the user's installed `claude` and `codex` commands, run as
 * text-only models.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ProviderKind".
 */
export type ProviderKind =
  "openai" | "anthropic" | "gemini" | "ollama" | "openai_compatible" | "claude_cli" | "codex_cli";
/**
 * `POST …/ask/runs`: the run's own stream.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RunEvent".
 */
export type RunEvent =
  | {
      data: {
        model?: string | null;
        run_id: string;
        thread_id: string;
        turn_id: string;
      };
      event: "run.started";
    }
  | {
      data: {
        steps: string[];
      };
      event: "plan";
    }
  | {
      data: {
        args: unknown;
        by: RunActor;
        call_id: string;
        tool: McpToolName;
      };
      event: "tool.call";
    }
  | {
      data: {
        call_id: string;
        handles: string[];
        ms: number;
        rows: number;
      };
      event: "tool.result";
    }
  | {
      data: {
        links: LinkId[];
        nodes: NodeId[];
        sentences: Sentence[];
      };
      event: "answer";
    }
  | {
      data: {
        budget_tokens: number;
        left_out: number;
        used_tokens: number;
      };
      event: "budget";
    }
  | {
      data: {
        text: string;
      };
      event: "tail";
    }
  | {
      data: Sentence;
      event: "sentence";
    }
  | {
      data: {
        sentences: Sentence[];
      };
      event: "answer.replace";
    }
  | {
      data: Usage;
      event: "usage";
    }
  | {
      data: {
        text: string;
      };
      event: "notice";
    }
  | {
      data: Problem;
      event: "error";
    }
  | {
      data: {
        stats: unknown;
        status: RunStatus;
      };
      event: "done";
    };
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RunActor".
 */
export type RunActor = "engine" | "model";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RunStatus".
 */
export type RunStatus = ("done" | "stopped" | "failed") | "fallback";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SearchKind".
 */
export type SearchKind = "service" | "module" | "file" | "symbol" | "concept" | "operation";
/**
 * `GET /api/v1/events`: one stream for every workspace (ruling R15). The current state is sent on
 * connect.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ServerEvent".
 */
export type ServerEvent =
  | {
      data: {
        freshness: Freshness;
        ws: string;
      };
      event: "freshness";
    }
  | {
      data: {
        by: Actor;
        job_id: string;
        kind: JobKind;
        ws: string;
      };
      event: "job.started";
    }
  | {
      data: {
        done: number;
        eta_s?: number | null;
        job_id: string;
        repo?: string | null;
        stage: string;
        total: number;
      };
      event: "job.progress";
    }
  | {
      data: {
        error?: Problem | null;
        generation?: number | null;
        job_id: string;
        ok: boolean;
        took_ms: number;
      };
      event: "job.finished";
    }
  | {
      data: {
        fact_hash: string;
        generation: number;
        ws: string;
      };
      event: "index.changed";
    }
  | {
      data: {
        etag: string;
        file: string;
        ws: string;
      };
      event: "config.changed";
    }
  | {
      data: ActivityItem;
      event: "activity.new";
    }
  | {
      data: {
        ids: string[];
      };
      event: "activity.read";
    }
  | {
      data: {};
      event: "workspaces.changed";
    };
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Bin".
 */
export type Bin = "day" | "week" | "month";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "MarkerKind".
 */
export type MarkerKind = "rename" | "rewrite";
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContextHandleKind".
 */
export type ContextHandleKind = "node" | "link" | "commit" | "operation";
/**
 * What became of one row the turn reached (AI-17).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "HandleOutcome".
 */
export type HandleOutcome = "cited" | "dropped" | "context" | "cut";

/**
 * Every Cartoline HTTP wire type. Generated from crates/cartoline-api; do not edit.
 */
export interface CartolineApi {
  ActivityItem: ActivityItem;
  ActivityRead: ActivityRead;
  Adapter: Adapter;
  AffectedSymbol: AffectedSymbol;
  AgentInstall: AgentInstall;
  AgentStatus: AgentStatus;
  AskCommand: AskCommand;
  ChangedFile: ChangedFile;
  CodeDiff: CodeDiff;
  Commit: Commit;
  CommitContractVersion: CommitContractVersion;
  CommitFile: CommitFile;
  CommitImpact: CommitImpact;
  CommitSymbols: CommitSymbols;
  Concept: Concept;
  ConceptDecision: ConceptDecision;
  ConfigFile: ConfigFile;
  ConfigWrite: ConfigWrite;
  Consumer: Consumer;
  Contract: Contract;
  ContractDiff: ContractDiff;
  ContractVersion: ContractVersion;
  Correction: Correction;
  CorrectionRequest: CorrectionRequest;
  CoverageRow: CoverageRow;
  CreateWorkspace: CreateWorkspace;
  CreatedWorkspace: CreatedWorkspace;
  CrossServiceCounts: CrossServiceCounts;
  DiffHunk: DiffHunk;
  DiffSide: DiffSide;
  DiffStatus: DiffStatus;
  DiscoverRequest: DiscoverRequest;
  Discovery: Discovery;
  Entrypoint: Entrypoint;
  EntrypointCounts: EntrypointCounts;
  EntrypointDetail: EntrypointDetail;
  EntrypointReachDelta: EntrypointReachDelta;
  Environment: Environment;
  ErrorBody: ErrorBody;
  ExtractorInfo: ExtractorInfo;
  FileChange: FileChange;
  FileDiff: FileDiff;
  FileHunks: FileHunks;
  FileVersion: FileVersion;
  Freshness: Freshness;
  FsEntry: FsEntry;
  GraphParams: GraphParams;
  GraphSlice: GraphSlice;
  HunkRange: HunkRange;
  HunkStatus: HunkStatus;
  ImpactRequest: ImpactRequest;
  ImpactResult: ImpactResult;
  ImpactRoute: ImpactRoute;
  IndexRun: IndexRun;
  IndexingSettings: IndexingSettings;
  Job: Job;
  JobRequest: JobRequest;
  KeyMigration: KeyMigration;
  KeyWrite: KeyWrite;
  Lineage: Lineage;
  Link: Link;
  LinkChange: LinkChange;
  LinkDetail: LinkDetail;
  McpTool: McpTool;
  Meta: Meta;
  MigrateKeys: MigrateKeys;
  Migrated: Migrated;
  Node: Node;
  NodeDetail: NodeDetail;
  OverlayPosition: OverlayPosition;
  Owner: Owner;
  PathLinkChange: PathLinkChange;
  PathResult: PathResult;
  Prefs: Prefs;
  Privacy: Privacy;
  PrivacyStatus: PrivacyStatus;
  Provider: Provider;
  ProviderTest: ProviderTest;
  ProviderWrite: ProviderWrite;
  RankedNode: RankedNode;
  Reach: Reach;
  ReachSummary: ReachSummary;
  ReadParams: ReadParams;
  Repo: Repo;
  Rule: Rule;
  RuleCommit: RuleCommit;
  RuleViolation: RuleViolation;
  RunEvent: RunEvent;
  RunRequest: RunRequest;
  SearchResult: SearchResult;
  SearchResults: SearchResults;
  Selection: Selection;
  ServerEvent: ServerEvent;
  Service: Service;
  ServiceReach: ServiceReach;
  SymbolCalls: SymbolCalls;
  SymbolChange: SymbolChange;
  SymbolEntry: SymbolEntry;
  SymbolKind: SymbolKind;
  SymbolTotals: SymbolTotals;
  Thread: Thread;
  TimelineDensity: TimelineDensity;
  TimelineMarker: TimelineMarker;
  TouchedSymbol: TouchedSymbol;
  TurnContext: TurnContext;
  Unresolved: Unresolved;
  Version: Version;
  WorkspaceSummary: WorkspaceSummary;
}
/**
 * One row of the activity list (FE-16), kept in the workspace's ask.db. `text` and `detail` hold
 * repo and author names, which are untrusted: the app renders them as text. Never file contents.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ActivityItem".
 */
export interface ActivityItem {
  at: string;
  /**
   * Who ran it and which version: "Indexed by the background sync · cartoline 0.4.0".
   */
  detail: string;
  /**
   * The app view the row opens, as a path and hash.
   */
  href: string;
  /**
   * `<workspace>:<row>`.
   */
  id: string;
  kind: ActivityKind;
  /**
   * "billing-service synced to 3e0d7a2 · 3 commits by Tom Ellery and Jon Reyes", at most 120
   * characters.
   */
  text: string;
  unread: boolean;
  ws: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ActivityRead".
 */
export interface ActivityRead {
  /**
   * Marks these read; empty marks everything read.
   */
  ids: string[];
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Adapter".
 */
export interface Adapter {
  allowed: boolean;
  kind: AdapterKind;
  name: string;
  version: string;
}
/**
 * A symbol that depends on a touched one: it calls it, directly or through others.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "AffectedSymbol".
 */
export interface AffectedSymbol {
  /**
   * Calls between it and a touched symbol (1 is a direct caller).
   */
  depth: number;
  /**
   * The weakest call on the best path that reaches it.
   */
  level: ConfidenceLevel;
  name: string;
  path: string;
  /**
   * A symbol id, or the file's id for code at the top of a file.
   */
  symbol: NodeId;
  /**
   * The symbol it calls on that path.
   */
  via: NodeId;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "AgentInstall".
 */
export interface AgentInstall {
  agent: string;
  shared?: boolean;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "AgentStatus".
 */
export interface AgentStatus {
  config_path?: string | null;
  detected: boolean;
  id: string;
  installed: boolean;
  name: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "AskCommand".
 */
export interface AskCommand {
  name: string;
  summary: string;
}
/**
 * `GET …/commits/{sha}/files`: one file the commit changed, binary and moved files included.
 * `added` and `removed` are the stored hunks' line counts, null when none are stored (binary, over
 * 1 MB, an exact move, or indexed before hunks were kept).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ChangedFile".
 */
export interface ChangedFile {
  added?: number | null;
  change: FileChange;
  file: NodeId;
  old_path?: string | null;
  path: string;
  removed?: number | null;
}
/**
 * `GET …/diff`: a file at a commit against its first parent, or against `base`. At most 5,000
 * lines and 256 KB an answer; `next_cursor` asks for the lines after, inside a group when one is
 * over the caps.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CodeDiff".
 */
export interface CodeDiff {
  /**
   * Lines added and removed over the whole diff, not only this page.
   */
  added: number;
  file: NodeId;
  hunks: DiffHunk[];
  /**
   * For `unchanged`: the commit the file last changed at, up to this one.
   */
  last_change?: CommitRef | null;
  new?: DiffSide | null;
  new_total?: number | null;
  next_cursor?: string | null;
  old?: DiffSide | null;
  /**
   * Line counts of each side, when its text was read.
   */
  old_total?: number | null;
  removed: number;
  /**
   * Percent, for a move with an edit.
   */
  similarity?: number | null;
  status: DiffStatus;
}
/**
 * One group of changes with its context, as `git diff` prints it: `@@ -old_start,old_len
 * +new_start,new_len @@`, then each line with a ' ', '+' or '-' prefix.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "DiffHunk".
 */
export interface DiffHunk {
  lines: string[];
  /**
   * A line over 4 KB was cut.
   */
  long_line: boolean;
  new_len: number;
  new_start: number;
  old_len: number;
  old_start: number;
  /**
   * The group alone is over the answer's cap, so this piece stops early and the next page
   * (`next_cursor`) starts with the rest of it. The header numbers only the lines sent.
   */
  truncated: boolean;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CommitRef".
 */
export interface CommitRef {
  seq: number;
  sha: string;
}
/**
 * One side of a file diff: the path the file had, the commit that version came in with, and the
 * blob id (hex). Page its text with `…/source?node=<file>&commit=<commit.sha>`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "DiffSide".
 */
export interface DiffSide {
  blob: string;
  commit: CommitRef;
  path: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Commit".
 */
export interface Commit {
  author: string;
  /**
   * Corrected time on the merged timeline.
   */
  date: string;
  message: string;
  repo: RepoId;
  seq: number;
  sha: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CommitContractVersion".
 */
export interface CommitContractVersion {
  breaking_count: number;
  changes: number;
  contract: string;
  /**
   * The version's number within its contract, from 1.
   */
  n: number;
  summary: string;
  title: string;
}
/**
 * One file a commit touched. Lines come from the stored hunks; a file with none (binary, over
 * the size cap, or indexed before hunks were kept) says `counted: false` and counts 0.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CommitFile".
 */
export interface CommitFile {
  added: number;
  change: FileChange;
  counted: boolean;
  file: NodeId;
  path: string;
  removed: number;
}
/**
 * `GET …/commits/{sha}/impact` (XS-21): what one commit did to the links, the entrypoints, the
 * contracts and the files, and where it sits on its first-parent line.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CommitImpact".
 */
export interface CommitImpact {
  /**
   * Links that opened at this commit (valid_from).
   */
  added_links: Link[];
  /**
   * Node ids that depend, directly or not, on what the commit touched.
   */
  affected: NodeId[];
  /**
   * The message and author are repo text: untrusted, shown as plain text.
   */
  commit: Commit;
  /**
   * Contract versions created at this commit.
   */
  contracts: CommitContractVersion[];
  /**
   * How many of those join two services.
   */
  cross_service: CrossServiceCounts;
  /**
   * Entrypoints whose reach differs from the commit's first parent, largest change first.
   */
  entrypoints: EntrypointReachDelta[];
  /**
   * Files the commit touched, with line counts from its hunks.
   */
  files: CommitFile[];
  /**
   * The commit after it; none at the tip.
   */
  next?: string | null;
  /**
   * Set when the commit belongs to an open branch overlay instead of the indexed branch.
   */
  overlay?: OverlayPosition | null;
  /**
   * Links an overlay commit opened and closed, by path (an overlay holds no nodes).
   */
  overlay_links: PathLinkChange[];
  /**
   * The commit before this one on its repo's first-parent line (on an overlay: the step before,
   * or the merge base for the first).
   */
  prev?: string | null;
  /**
   * Links that closed at it (valid_to).
   */
  removed_links: Link[];
  /**
   * A cap (files listed, entrypoints listed, the walk) cut one of the lists.
   */
  truncated: boolean;
}
/**
 * `lib/workspace.ts` Link: `type` becomes `kind`, and commits are given with their timeline step.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Link".
 */
export interface Link {
  added: CommitRef;
  confidence: Confidence;
  /**
   * `from` depends on `to`.
   */
  from: NodeId;
  id: LinkId;
  kind: LinkKind;
  removed?: CommitRef | null;
  to: NodeId;
}
/**
 * The server sends `level`; clients never derive it from `score` (ruling R20).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Confidence".
 */
export interface Confidence {
  evidence: Evidence[];
  level: ConfidenceLevel;
  score: number;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Evidence".
 */
export interface Evidence {
  file?: string | null;
  kind: EvidenceKind;
  /**
   * 1-based.
   */
  line?: number | null;
  note: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CrossServiceCounts".
 */
export interface CrossServiceCounts {
  added: number;
  removed: number;
}
/**
 * An entrypoint whose reach (what it reaches over live links) differs across a commit.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "EntrypointReachDelta".
 */
export interface EntrypointReachDelta {
  after: number;
  /**
   * Nodes reached at the first parent, and at the commit.
   */
  before: number;
  /**
   * Nodes reached now and not before, and the other way round.
   */
  gained: number;
  id: string;
  kind: EntrypointKind;
  label: string;
  lost: number;
  node: NodeId;
}
/**
 * Where a commit sits on a branch overlay.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "OverlayPosition".
 */
export interface OverlayPosition {
  /**
   * The merge base's sha.
   */
  base: string;
  /**
   * 1 for the first commit after the merge base.
   */
  n: number;
  /**
   * The ref the overlay was made for. Untrusted text.
   */
  reference: string;
  /**
   * Commits the overlay holds.
   */
  steps: number;
}
/**
 * A link between two paths that an overlay commit opens or closes.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "PathLinkChange".
 */
export interface PathLinkChange {
  dst: string;
  /**
   * `import` or `package`.
   */
  kind: string;
  /**
   * True when the change opens it, false when it closes it.
   */
  opened: boolean;
  src: string;
}
/**
 * `GET …/commits/{sha}/symbols`: what a commit changed, by symbol, and what calls it (XS-26).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CommitSymbols".
 */
export interface CommitSymbols {
  commit: Commit;
  /**
   * Entrypoints (their ids) that start in a touched or reached file.
   */
  entrypoints: string[];
  files: FileHunks[];
  /**
   * Callers, direct and indirect, of the touched symbols, best level first.
   */
  reach: AffectedSymbol[];
  /**
   * Touched plus reached.
   */
  total: SymbolTotals;
  /**
   * Symbols the hunks touch, and the files and services they are in.
   */
  touched: SymbolTotals;
  /**
   * True when the reach walk was cut at its caps.
   */
  truncated: boolean;
  /**
   * Changed files with no stored hunks: not mapped, and not "touched nothing".
   */
  unknown_files: number;
}
/**
 * A changed file of a commit and the symbols its hunks touch.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "FileHunks".
 */
export interface FileHunks {
  file: NodeId;
  hunks: HunkRange[];
  path: string;
  status: HunkStatus;
  symbols: TouchedSymbol[];
}
/**
 * One hunk with the symbols it touches, on either side of the diff.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "HunkRange".
 */
export interface HunkRange {
  new_len: number;
  new_start: number;
  old_len: number;
  /**
   * git's `@@ -old_start,old_len +new_start,new_len @@` numbers.
   */
  old_start: number;
  symbols: NodeId[];
}
/**
 * A symbol a commit touched, with the lines changed inside it and not inside a symbol nested in it.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "TouchedSymbol".
 */
export interface TouchedSymbol {
  /**
   * Lines added and removed.
   */
  added: number;
  change: SymbolChange;
  kind: SymbolKind;
  name: string;
  removed: number;
  symbol: NodeId;
}
/**
 * The totals the Impact view heads with: "46 symbols in 19 files across 3 services".
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SymbolTotals".
 */
export interface SymbolTotals {
  files: number;
  services: number;
  symbols: number;
}
/**
 * A named idea and what carries it in each layer (XS-28). Names are repo text: untrusted, at
 * most 100 characters.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Concept".
 */
export interface Concept {
  /**
   * What the overrides file says about it, when it says anything.
   */
  decision?: ConceptDecisionKind | null;
  /**
   * The service most members are in; empty when none is.
   */
  domain: string;
  /**
   * The normalised name (`credit-note`), or two joined by `~` for a proposal to merge them.
   */
  id: string;
  members: ConceptMember[];
  name: string;
  /**
   * The distinct nodes of the members.
   */
  nodes: NodeId[];
  status: ConceptStatus;
  /**
   * One line, model-written (AI-21); empty until then.
   */
  summary: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConceptMember".
 */
export interface ConceptMember {
  /**
   * What the member is, from repo text: `schema Invoice`, `table invoices`. Untrusted.
   */
  how: string;
  layer: ConceptLayer;
  level: ConceptLevel;
  /**
   * The name as written. Untrusted.
   */
  name: string;
  node: NodeId;
}
/**
 * A decision about a concept (XS-28, ruling N7), written to the `concepts:` section of
 * `cartoline.overrides.yaml`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConceptDecision".
 */
export interface ConceptDecision {
  decision: ConceptDecisionKind;
  dry_run?: boolean;
  /**
   * Why, for the next reader: data only, 1 to 500 characters.
   */
  reason: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConfigFile".
 */
export interface ConfigFile {
  /**
   * Compare with `If-Match` on `PUT`.
   */
  etag: string;
  yaml: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ConfigWrite".
 */
export interface ConfigWrite {
  yaml: string;
}
/**
 * Who calls an entrypoint: a link into its operation or channel, or a client the manifest
 * declares. Corrections and declared clients carry `overridden`, the view's "override" chip.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Consumer".
 */
export interface Consumer {
  level: ConfidenceLevel;
  link?: LinkId | null;
  /**
   * A declared client's name: untrusted text (F8).
   */
  name?: string | null;
  /**
   * The calling file; none for a declared client.
   */
  node?: NodeId | null;
  overridden: boolean;
}
/**
 * `lib/model.ts` Spec. Served from `…/contracts`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Contract".
 */
export interface Contract {
  counts: ContractCounts;
  file: string;
  id: string;
  kind: SpecKind;
  name: string;
  operations: Operation[];
  service: NodeId;
  /**
   * The service's undocumented routes, on its first spec.
   */
  undocumented: UndocumentedRoute[];
}
/**
 * The four counts of the Contracts view.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContractCounts".
 */
export interface ContractCounts {
  operations: number;
  spec_only: number;
  sync: number;
  undocumented: number;
}
/**
 * An operation of a spec. `id` is `o<row>`, not a node.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Operation".
 */
export interface Operation {
  callers: Caller[];
  handler?: NodeId | null;
  id: NodeId;
  method: Method;
  operation_id?: string | null;
  /**
   * With the spec's base path, as the spec writes it: `/v1/orders/{id}`.
   */
  path: string;
  /**
   * For an event operation (an AsyncAPI channel, XS-16): the files that publish to the channel
   * and the files that subscribe to it, with how sure the best event link of each is.
   */
  publishers?: Caller[];
  status: OperationStatus;
  subscribers?: Caller[];
  /**
   * From the spec: untrusted text (F8), at most 200 characters.
   */
  summary?: string | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Caller".
 */
export interface Caller {
  confidence: Confidence;
  node: NodeId;
}
/**
 * A route of a service that has a spec, which no spec lists.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "UndocumentedRoute".
 */
export interface UndocumentedRoute {
  /**
   * The file that serves it.
   */
  handler: NodeId;
  method: Method;
  /**
   * The route's template: `/orders/{}`.
   */
  path: string;
}
/**
 * `…/contracts/{id}/diff`: every change between two versions, recomputed on request.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContractDiff".
 */
export interface ContractDiff {
  /**
   * The spec reads other files; the diff is of the root file alone.
   */
  approximate: boolean;
  changes: SpecChange[];
  from: number;
  to: number;
}
/**
 * One change of a diff, breaking or not.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SpecChange".
 */
export interface SpecChange {
  breaking: boolean;
  kind: string;
  subject: string;
  summary: string;
}
/**
 * A spec's history (XS-19): one row per distinct spec along first-parent history, oldest first.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContractVersion".
 */
export interface ContractVersion {
  breaking: BreakingChange[];
  /**
   * How many of them are breaking; `breaking` lists the first 200.
   */
  breaking_count: number;
  /**
   * Changes from the version before; 0 for v1.
   */
  changes: number;
  /**
   * The commit where this spec came to be.
   */
  commit: Commit;
  /**
   * 1 for the first spec the file had.
   */
  n: number;
  /**
   * Hex SHA-256 of the canonical operations and schemas.
   */
  spec_hash: string;
  /**
   * Built from the diff, never by a model. Untrusted text (names from the spec).
   */
  summary: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "BreakingChange".
 */
export interface BreakingChange {
  /**
   * Who called the operation in the commit before the change; empty for a schema change.
   */
  callers: Caller[];
  /**
   * `operation_removed`, `field_removed`, `type_narrowed`, ...
   */
  kind: string;
  /**
   * `get /orders/{id}` or `Order.status`.
   */
  subject: string;
  summary: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Correction".
 */
export interface Correction {
  action: CorrectionAction;
  at: string;
  by: string;
  confidence?: ConfidenceLevel | null;
  id: string;
  key: LinkKey;
  reason: string;
  /**
   * The correction no longer matches any link.
   */
  stale: boolean;
  to?: string | null;
}
/**
 * A link named by people-readable parts (ruling R28: the nested key object).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkKey".
 */
export interface LinkKey {
  from: string;
  kind: LinkKind;
  op?: string | null;
  table?: string | null;
  to?: string | null;
  topic?: string | null;
}
/**
 * `POST …/corrections`, and MCP `correct`. `reason` is 1 to 500 characters.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CorrectionRequest".
 */
export interface CorrectionRequest {
  action: CorrectionAction;
  confidence?: ConfidenceLevel | null;
  dry_run?: boolean;
  key: LinkKey;
  reason: string;
  to?: string | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CoverageRow".
 */
export interface CoverageRow {
  done: number;
  /**
   * The reason that affects the most rows.
   */
  gap?: Problem | null;
  /**
   * Every reason, most rows first (XS-14).
   */
  gaps: GapGroup[];
  id: string;
  label: string;
  /**
   * In percent: the manifest's `coverage.targets`, else the default; none for `handlers`.
   */
  target?: number | null;
  total: number;
}
/**
 * A what, why and try triple inside a payload (not an HTTP error).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Problem".
 */
export interface Problem {
  try: string;
  what: string;
  why: string;
}
/**
 * The unresolved rows of one reason (XS-14). `reason` can carry repo text: untrusted text (F8).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "GapGroup".
 */
export interface GapGroup {
  reason: string;
  rows: number;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CreateWorkspace".
 */
export interface CreateWorkspace {
  /**
   * Also write `cartoline.yaml` in the workspace folder (C7); never overwrites one.
   */
  manifest?: boolean;
  name?: string | null;
  path: string;
  workspace_file?: string | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CreatedWorkspace".
 */
export interface CreatedWorkspace {
  job_id: string;
  workspace: WorkspaceSummary;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "WorkspaceSummary".
 */
export interface WorkspaceSummary {
  built_at?: string | null;
  commits: number;
  demo: boolean;
  files: number;
  id: string;
  modules: number;
  name: string;
  path: string;
  repos: number;
  services: number;
  state: IndexState;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "DiscoverRequest".
 */
export interface DiscoverRequest {
  path: string;
  workspace_file?: string | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Discovery".
 */
export interface Discovery {
  /**
   * From a measured rate, not a guess.
   */
  estimate_s?: number | null;
  folders: DiscoveredFolder[];
  services: Service[];
}
/**
 * One row of the C1 and C2 resolution table.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "DiscoveredFolder".
 */
export interface DiscoveredFolder {
  folder: string;
  name: string;
  reason?: string | null;
  repo?: string | null;
  result: FolderResult;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Service".
 */
export interface Service {
  /**
   * The file that rule read, repository-relative: `cartoline.yaml`, a catalog or workspace file,
   * or a package's own manifest; none for `repo` (board S04's "Detected from").
   */
  detect_source?: string | null;
  /**
   * The C6 rule that found it: `manifest`, `scope`, `backstage`, `pnpm`, `npm-workspaces`,
   * `go.work`, `nx`, `cargo`, `composer` or `repo` (board S04).
   */
  detected_by?: string | null;
  domain?: string | null;
  id: NodeId;
  /**
   * A workspace package with no deployable marker (C6).
   */
  library: boolean;
  name: string;
  paths: string[];
  repo: RepoId;
  tags: string[];
}
/**
 * What starts work in a service (XS-20). `id` is not a node.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Entrypoint".
 */
export interface Entrypoint {
  /**
   * Links into it, and declared clients.
   */
  consumers: number;
  id: string;
  kind: EntrypointKind;
  label: string;
  /**
   * The file it starts in.
   */
  node: NodeId;
  /**
   * Nodes it reaches ("Symbols reached"), counted on the links at the date.
   */
  reach: number;
  /**
   * Schema mismatches of an HTTP entrypoint's handler at the last run (XS-29); 0 at a past date.
   */
  schema_mismatch: number;
  service?: NodeId | null;
}
/**
 * `GET …/entrypoints/counts`: the numbers the Entrypoints view's heading and filters show, so the
 * list can be paged without counting it on the client.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "EntrypointCounts".
 */
export interface EntrypointCounts {
  kinds: KindCount[];
  /**
   * Services that have at least one entrypoint.
   */
  services: number;
  total: number;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "KindCount".
 */
export interface KindCount {
  count: number;
  kind: EntrypointKind;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "EntrypointDetail".
 */
export interface EntrypointDetail {
  consumers: Consumer[];
  entrypoint: Entrypoint;
  /**
   * Where the handler's response type disagrees with the spec, at the last run (XS-29); empty
   * at a past date and where the type can't be read.
   */
  mismatches: SchemaMismatch[];
  reach: ReachSummary;
}
/**
 * A handler's response type against the spec's response schema (XS-29), read from source text:
 * the level is always `likely`. `callers` is filled for a `removed` field.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SchemaMismatch".
 */
export interface SchemaMismatch {
  callers: FieldCaller[];
  detail: string;
  /**
   * The field, dotted from the response schema when nested: untrusted text (F8).
   */
  field: string;
  /**
   * The handler function: untrusted text (F8).
   */
  handler: string;
  kind: SchemaMismatchKind;
  level: ConfidenceLevel;
  /**
   * The handler's file.
   */
  node: NodeId;
  /**
   * The spec schema the field belongs to.
   */
  schema: string;
}
/**
 * A code site that reads a field off the typed response of an operation's client call.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "FieldCaller".
 */
export interface FieldCaller {
  line: number;
  /**
   * The file that reads it.
   */
  node: NodeId;
  /**
   * The function around the read: untrusted text (F8); empty at the top of a file.
   */
  symbol: string;
}
/**
 * What an entrypoint reaches over the links valid at the date, by service, biggest first.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ReachSummary".
 */
export interface ReachSummary {
  nodes: number;
  services: ServiceReach[];
  /**
   * A bound (64 hops, 50,000 nodes) stopped the walk.
   */
  truncated: boolean;
}
/**
 * The nodes an entrypoint reaches in one service.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ServiceReach".
 */
export interface ServiceReach {
  nodes: number;
  service: NodeId;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Environment".
 */
export interface Environment {
  /**
   * The workspace's default: `default_environment`, else `prod`, else the first.
   */
  is_default: boolean;
  name: string;
  /**
   * Key to value, as of the newest commit: only values that classify as locators (XS-10).
   */
  values: {
    [k: string]: string;
  };
}
/**
 * Every error response, whatever the status code.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ErrorBody".
 */
export interface ErrorBody {
  error: ApiError;
  schema: number;
}
/**
 * E1 on the wire: what, why and what to try.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ApiError".
 */
export interface ApiError {
  code: ErrorCode;
  details?: unknown;
  try: string;
  what: string;
  why: string;
}
/**
 * An extractor the index holds facts from (IDX-21), with the live files it read.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ExtractorInfo".
 */
export interface ExtractorInfo {
  files: number;
  name: string;
  /**
   * The newest version that wrote facts.
   */
  version: string;
}
/**
 * What a write to a committed file did, or would do.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "FileDiff".
 */
export interface FileDiff {
  applied: boolean;
  diff: string;
  file: string;
}
/**
 * `GET …/nodes/{id}/versions`: one commit that changed a file, newest first.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "FileVersion".
 */
export interface FileVersion {
  added?: number | null;
  change: FileChange;
  commit: Commit;
  old_path?: string | null;
  path: string;
  removed?: number | null;
}
/**
 * What every read says about how current the index is (D1).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Freshness".
 */
export interface Freshness {
  /**
   * Commits behind, summed over repos.
   */
  behind: number;
  built_at?: string | null;
  error?: Problem | null;
  format_version: number;
  /**
   * 0 to 1 while syncing.
   */
  progress?: number | null;
  repos: RepoBehind[];
  state: IndexState;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RepoBehind".
 */
export interface RepoBehind {
  behind: number;
  behind_capped: boolean;
  name: string;
  repo: RepoId;
}
/**
 * `GET /api/v1/fs/list`: names and three flags only (ruling R25). The list reads only the folder
 * asked for, never inside a child, so listing home can't raise macOS privacy prompts for Desktop,
 * Documents or Downloads; the flags are null (unknown) and a folder is read when it is opened.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "FsEntry".
 */
export interface FsEntry {
  has_children?: boolean | null;
  has_workspace_file?: boolean | null;
  is_repo?: boolean | null;
  name: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "GraphParams".
 */
export interface GraphParams {
  at?: string | null;
  branch?: string | null;
  /**
   * Comma-separated link kinds.
   */
  kinds?: string | null;
  lod?: Lod | null;
  min_confidence?: ConfidenceLevel | null;
  owner?: string | null;
  /**
   * `from..to`, two `at` values.
   */
  range?: string | null;
  repo?: RepoId | null;
  scope?: NodeId | null;
}
/**
 * `GET …/graph`: one level's nodes and links, columnar so 60k nodes and 200k links stay small.
 * Column `i` of every node array describes node `i`; links index into the node columns.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "GraphSlice".
 */
export interface GraphSlice {
  at?: CommitRef | null;
  links: LinkColumns;
  lod: Lod;
  nodes: NodeColumns;
  /**
   * Set for `range=` requests: links live at any step in `[from, to)`.
   *
   * @minItems 2
   * @maxItems 2
   */
  range?: [CommitRef, CommitRef] | null;
  scope?: NodeId | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkColumns".
 */
export interface LinkColumns {
  added_seq: number[];
  /**
   * A correction in `cartoline.overrides.yaml` decides this link (XS-12).
   */
  corrected: boolean[];
  from: number[];
  id: LinkId[];
  kind: LinkKind[];
  level: ConfidenceLevel[];
  /**
   * -1 while the link is live.
   */
  removed_seq: number[];
  score: number[];
  to: number[];
  /**
   * How many file-level links this aggregated link stands for.
   */
  weight: number[];
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "NodeColumns".
 */
export interface NodeColumns {
  /**
   * Number of children one level down, for the expand affordance.
   */
  children: number[];
  id: NodeId[];
  kind: NodeKind[];
  name: string[];
  /**
   * Index of the parent node in these columns, or -1.
   */
  parent: number[];
  size: number[];
  /**
   * Stored layout position (I2).
   */
  x: number[];
  y: number[];
}
/**
 * `POST …/impact` carries exactly one of these. A `ref` refreshes that branch overlay (IDX-24);
 * nothing else writes, and the working tree is never written to the index.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ImpactRequest".
 */
export interface ImpactRequest {
  paths?: string[] | null;
  ref?: string | null;
  since?: string | null;
  working_tree?: boolean | null;
}
/**
 * What depends on the changed nodes, directly or not. A node's level is the weakest link on its
 * strongest path from a changed node.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ImpactResult".
 */
export interface ImpactResult {
  /**
   * The nodes the input named or changed.
   */
  changed: NodeId[];
  exact: NodeId[];
  guessed: NodeId[];
  likely: NodeId[];
  /**
   * The way each affected node is reached, nearest first within a level: at most 1,000 per
   * level, so a longer list has a path for its first 1,000 only.
   */
  routes: ImpactRoute[];
  /**
   * The services the affected nodes belong to.
   */
  services: NodeId[];
  /**
   * A resource cap (50k visited nodes, depth 12, 5 s) stopped the walk.
   */
  truncated: boolean;
  /**
   * Changed paths that name no indexed file (new or untracked files, ignored ones): the first
   * 50. Nothing depends on them yet.
   */
  unmatched: string[];
}
/**
 * The chain of links from a changed node to an affected one.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ImpactRoute".
 */
export interface ImpactRoute {
  level: ConfidenceLevel;
  node: NodeId;
  /**
   * The changed node first, then each dependent on the way, the affected node last.
   */
  path: NodeId[];
}
/**
 * One index run (IDX-22): when it ran, the binary that wrote it, and its coverage totals. The
 * totals are absent on a run that stopped before its end.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "IndexRun".
 */
export interface IndexRun {
  files_parsed?: number | null;
  files_total?: number | null;
  finished_at?: string | null;
  id: number;
  imports_resolved?: number | null;
  imports_total?: number | null;
  started_at: string;
  writer_version: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "IndexingSettings".
 */
export interface IndexingSettings {
  auto_sync: AutoSync;
  extractors: ExtractorSetting[];
  hooks: boolean;
  hourly_fetch: boolean;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ExtractorSetting".
 */
export interface ExtractorSetting {
  enabled: boolean;
  name: string;
  version: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Job".
 */
export interface Job {
  by: Actor;
  error?: Problem | null;
  id: string;
  kind: JobKind;
  started_at: string;
  state: JobState;
  took_ms?: number | null;
  ws: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "JobRequest".
 */
export interface JobRequest {
  kind: JobKind;
  repo?: RepoId | null;
}
/**
 * One key found in the browser's old `localStorage`, for `POST /api/v1/ai/migrate`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "KeyMigration".
 */
export interface KeyMigration {
  key: string;
  provider: string;
}
/**
 * The only request body with a key.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "KeyWrite".
 */
export interface KeyWrite {
  key: string;
}
/**
 * One row of `…/nodes/{id}/history` (board G10): a path the node had, and how it got it.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Lineage".
 */
export interface Lineage {
  from: CommitRef;
  path: string;
  /**
   * Percent of content kept, for `rename_similar`.
   */
  similarity?: number | null;
  /**
   * Null while the node still has this path.
   */
  to?: CommitRef | null;
  via: LineageVia;
}
/**
 * One row of `…/nodes/{id}/changes`: a commit that added or removed a link touching the scope.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkChange".
 */
export interface LinkChange {
  change: Change;
  commit: Commit;
  link: Link;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkDetail".
 */
export interface LinkDetail {
  /**
   * What the passes found, when a correction changed this link (`layer` is `correction`).
   */
  base?: LinkBase | null;
  closed?: Commit | null;
  /**
   * How `env` resolves the call, in order: the key the call site reads, the value it has there
   * and the host that value names.
   */
  config: LinkConfig[];
  /**
   * The entry of `cartoline.overrides.yaml` that decided this link, `c<position>-<fingerprint>`.
   */
  correction_id?: string | null;
  /**
   * The environment `config` is for (`?env=`, else the default); null when the link doesn't
   * depend on one (XS-09).
   */
  env?: string | null;
  /**
   * Every environment the link holds in.
   */
  envs: string[];
  /**
   * The code behind the link, by its role in it.
   */
  evidence: EvidenceGroups;
  interval: Interval;
  /**
   * The layer whose answer the map shows. Null until precedence layers exist (XS-08 onwards).
   */
  layer?: Layer | null;
  link: Link;
  /**
   * The commit that opened the link, and the one that closed it (null while live).
   */
  opened: Commit;
  /**
   * HTTP links: the call's method and route template.
   */
  operation?: LinkOperation | null;
  /**
   * A link between the same two services that closed in the commit this one opened.
   */
  replaced?: LinkId | null;
}
/**
 * A link's values before a correction (XS-12), for the inspector and for undo.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkBase".
 */
export interface LinkBase {
  level: ConfidenceLevel;
  score: number;
  /**
   * The far end the passes found; null when it is unchanged.
   */
  to?: NodeId | null;
}
/**
 * One step of the chain from a call site to a service: key, value, host (XS-09).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkConfig".
 */
export interface LinkConfig {
  /**
   * The host in `value`: the column the inspector shows per environment.
   */
  host: string;
  /**
   * `CATALOG_URL`.
   */
  key: string;
  /**
   * The file that sets it, repo-relative as the index sees paths; `cartoline.yaml` for a
   * value set by hand.
   */
  source: string;
  /**
   * What the key is set to: a URL without userinfo, query or fragment, or `host[:port]`.
   */
  value: string;
}
/**
 * Evidence by role. Contract rows wait for contracts (XS-08).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "EvidenceGroups".
 */
export interface EvidenceGroups {
  caller: EvidenceSite[];
  contract: EvidenceSite[];
  handler: EvidenceSite[];
}
/**
 * One place in a file that backs a link. `snippet` is repo text: show it as text, never markup.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "EvidenceSite".
 */
export interface EvidenceSite {
  end_line: number;
  extractor: string;
  file: string;
  /**
   * `literal`, `template` or `inferred`.
   */
  kind: string;
  /**
   * 1-based.
   */
  line: number;
  /**
   * At most 5 lines and 400 characters, secrets masked; null when the repo can't be read.
   */
  snippet?: string | null;
}
/**
 * `[from_seq, to_seq)` on the merged first-parent timeline.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Interval".
 */
export interface Interval {
  from_seq: number;
  to_seq?: number | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "LinkOperation".
 */
export interface LinkOperation {
  /**
   * Lower case: `get`.
   */
  method: string;
  /**
   * `/orders/{}`.
   */
  template: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "McpTool".
 */
export interface McpTool {
  access: Access;
  /**
   * One of the five Ask registers.
   */
  ask: boolean;
  name: McpToolName;
  summary: string;
}
/**
 * `GET /api/v1/meta` (A4).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Meta".
 */
export interface Meta {
  format_version: number;
  now: string;
  schema: number;
  version: string;
}
/**
 * The only body that carries several keys. Nothing comes back but provider ids.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "MigrateKeys".
 */
export interface MigrateKeys {
  keys: KeyMigration[];
}
/**
 * What a migration saved and what it left, by provider id.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Migrated".
 */
export interface Migrated {
  saved: string[];
  skipped: string[];
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Node".
 */
export interface Node {
  id: NodeId;
  kind: NodeKind;
  lang?: Lang | null;
  name: string;
  parent?: NodeId | null;
  path: string;
  /**
   * Owning service; null for the workspace root.
   */
  service?: NodeId | null;
  summary?: string | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "NodeDetail".
 */
export interface NodeDetail {
  added?: CommitRef | null;
  metrics: Metrics;
  node: Node;
  owners: string[];
  removed?: CommitRef | null;
  /**
   * AI-21. Only the app's node route fills it; MCP never carries it (F8).
   */
  summary?: NodeSummary | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Metrics".
 */
export interface Metrics {
  /**
   * Links added or removed in the 90 days before `at`.
   */
  churn: number;
  cross: number;
  fan_in: number;
  fan_out: number;
  links: number;
}
/**
 * AI-21: what a model wrote about a service, module or file. Untrusted text (F8): render it as
 * text, always with the "Written by a model" chip and this provenance.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "NodeSummary".
 */
export interface NodeSummary {
  /**
   * The files it was written from.
   */
  input_count: number;
  /**
   * "llama3.1:8b".
   */
  model: string;
  /**
   * Its inputs changed since; the text stays until the next run rewrites it.
   */
  stale: boolean;
  text: string;
  written_at: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Owner".
 */
export interface Owner {
  id: string;
  kind: OwnerKind;
  name: string;
  nodes: number;
  patterns: string[];
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "PathResult".
 */
export interface PathResult {
  direction: PathDirection;
  hops: Link[];
  /**
   * A path's level is its weakest hop.
   */
  level: ConfidenceLevel;
}
/**
 * Preferences moved to the server by ruling R1.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Prefs".
 */
export interface Prefs {
  appearance: Appearance;
  ask_placement: AskPlacement;
  keymap: {
    [k: string]: string;
  };
  pins: NodeId[];
  sidebar_open: boolean;
}
/**
 * `lib/model.ts` AppearanceSettings. `size` is a percentage: 90, 100, 115 or 130.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Appearance".
 */
export interface Appearance {
  contrast: Contrast;
  density: Density;
  hues: Hues;
  motion: Motion;
  size: number;
  theme: Theme;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Privacy".
 */
export interface Privacy {
  /**
   * A host the user has seen the off-machine notice for; remembered next to the settings.
   */
  acknowledge?: string | null;
  /**
   * Refuse every non-loopback provider for Ask and summaries (AI-20), in the policy itself.
   */
  local_only: boolean;
  summaries: boolean;
}
/**
 * What `GET /api/v1/ai/privacy` reports: the settings and two facts the server computed.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "PrivacyStatus".
 */
export interface PrivacyStatus {
  /**
   * The selected provider is not on this machine and has a key, so Ask would send text out.
   */
  ask_leaves_machine: boolean;
  /**
   * The host that would receive code-derived text; absent when nothing would leave.
   */
  host?: string | null;
  /**
   * The index and the MCP server accept only loopback connections. Always true (SRV-05).
   */
  index_loopback_only: boolean;
  local_only: boolean;
  /**
   * The one-time notice for `host` hasn't been acknowledged yet.
   */
  needs_notice: boolean;
  summaries: boolean;
}
/**
 * A key is write-only: the browser learns `key_saved` and nothing else (G4).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Provider".
 */
export interface Provider {
  base_url?: string | null;
  /**
   * Set for an installed agent (`claude_cli`, `codex_cli`) only.
   */
  cli?: CliStatus | null;
  id: string;
  key_saved: boolean;
  /**
   * Where the key comes from. `env` means set by the environment and locked.
   */
  key_source: KeySource;
  kind: ProviderKind;
  local: boolean;
  /**
   * The key comes from the environment, so the app can't change it.
   */
  locked: boolean;
  models: string[];
  name: string;
}
/**
 * What Cartoline found for an installed agent. Never a path, an email or an organisation.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CliStatus".
 */
export interface CliStatus {
  /**
   * What to do next, in words: a command to run in a terminal, or why an update is needed.
   */
  hint?: string | null;
  state: CliState;
  /**
   * What `--version` printed, cut to the version itself.
   */
  version?: string | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ProviderTest".
 */
export interface ProviderTest {
  error?: Problem | null;
  models: string[];
  ms: number;
  ok: boolean;
}
/**
 * The only request bodies with a `base_url`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ProviderWrite".
 */
export interface ProviderWrite {
  base_url?: string | null;
  kind: ProviderKind;
  name: string;
}
/**
 * One row of `…/nodes/{id}/ranking`: a file in the scope and how much depends on it (blast
 * radius), as `lib/workspace.ts` `ranking` computes it.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RankedNode".
 */
export interface RankedNode {
  /**
   * `used_by` now minus `used_by` 90 days before `at`.
   */
  delta: number;
  node: Node;
  /**
   * Live links into the file at `at`.
   */
  used_by: number;
  /**
   * Live links out of it at `at`.
   */
  uses: number;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Reach".
 */
export interface Reach {
  links: LinkId[];
  nodes: NodeId[];
  /**
   * A resource cap stopped the walk.
   */
  truncated: boolean;
}
/**
 * Common read parameters. Every read takes them; each route documents which it honours.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ReadParams".
 */
export interface ReadParams {
  at?: string | null;
  cursor?: string | null;
  /**
   * An environment name (XS-09), for the reads that depend on one. Absent: the workspace's
   * default, `default_environment` in the manifest, else `prod`, else the first.
   */
  env?: string | null;
  /**
   * Comma-separated optional parts, e.g. `summary,metrics`.
   */
  include?: string | null;
  /**
   * Default 50, maximum 1,000.
   */
  limit?: number | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Repo".
 */
export interface Repo {
  /**
   * Commits behind, capped at 1,000.
   */
  behind: number;
  /**
   * True when `behind` hit the cap; show it as "1000+".
   */
  behind_capped: boolean;
  branch: string;
  commits: number;
  /**
   * Computed after the answer and cached; null on a first read (D1).
   */
  dirty?: boolean | null;
  head: string;
  id: RepoId;
  indexed_commit?: string | null;
  name: string;
  path: string;
}
/**
 * An architecture rule of cartoline.yaml with what it finds now (XS-22).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Rule".
 */
export interface Rule {
  baselined: number;
  /**
   * The rule's `reason`: untrusted text from the repo (F8).
   */
  description: string;
  /**
   * The rule's name, which the baseline and violations use.
   */
  id: string;
  /**
   * `forbid` or `no_cycles`.
   */
  kind: string;
  /**
   * `error` fails `cartoline check`; `warn` and `info` only print.
   */
  severity: string;
  /**
   * Violations that hold now, baselined ones included.
   */
  violations: number;
}
/**
 * One commit of the merged timeline and what the rules say of it (`GET …/rules/commits`).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RuleCommit".
 */
export interface RuleCommit {
  commit: Commit;
  /**
   * Error-severity violations, not baselined, that held after the commit: what fails
   * `cartoline check` there.
   */
  failing: number;
  /**
   * Every violation that held after the commit, baselined ones and warnings included.
   */
  violations: number;
}
/**
 * A link a rule forbids, in the natural keys of cartoline.baseline.json. It carries the link's
 * intervals, so whether a commit passes is a lookup.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RuleViolation".
 */
export interface RuleViolation {
  baselined: boolean;
  /**
   * `service:path`; untrusted text.
   */
  from: string;
  /**
   * The steps it held over: from, and to (none while it still holds).
   */
  intervals: [number, number | null][];
  /**
   * The link kind: `import`, `package`, `http`, `event` or `db`.
   */
  kind: string;
  level?: ConfidenceLevel | null;
  /**
   * It holds at the newest commit.
   */
  live: boolean;
  op?: string | null;
  rule: string;
  severity: string;
  to: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Sentence".
 */
export interface Sentence {
  cites: string[];
  p: number;
  text: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Usage".
 */
export interface Usage {
  cache_write_tokens: number;
  cached_tokens: number;
  completion_tokens: number;
  /**
   * Dollars, only when the registry entry has prices (AI-14).
   */
  cost_usd?: number | null;
  /**
   * The provider is local: show "local", not money.
   */
  local: boolean;
  prompt_tokens: number;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RunRequest".
 */
export interface RunRequest {
  at?: string | null;
  /**
   * Node ids picked with @.
   */
  mentions?: NodeId[];
  question: string;
  thread_id?: string | null;
  ultra?: boolean;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SearchResult".
 */
export interface SearchResult {
  id: NodeId;
  kind: SearchKind;
  name: string;
  path: string;
  service?: NodeId | null;
}
/**
 * `GET …/search`: the hits best first (bm25, then fan-in, then shorter paths), and when nothing
 * matched, the nearest name (board G05's "did you mean").
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SearchResults".
 */
export interface SearchResults {
  near?: SearchResult | null;
  results: SearchResult[];
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Selection".
 */
export interface Selection {
  model: string;
  /**
   * The ids the composer's picker lists; at most 6.
   */
  models: string[];
  provider: string;
  /**
   * Index into low, medium, high, xhigh, max.
   */
  tier: number;
  ultra: boolean;
}
/**
 * `GET …/symbols/{id}`: the callers and callees of one symbol, grouped by file. The first three
 * files of each side are expanded; guessed calls are counted in `hidden_guessed` and listed only
 * with `include=guessed`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SymbolCalls".
 */
export interface SymbolCalls {
  callees: FileGroup[];
  callers: FileGroup[];
  /**
   * Callers and callees found by name alone that this answer leaves out.
   */
  hidden_guessed: number;
  symbol: SymbolEntry;
  /**
   * True when the files that mention the symbol's name were too many to read all of them.
   */
  truncated: boolean;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "FileGroup".
 */
export interface FileGroup {
  /**
   * Call sites they account for.
   */
  calls: number;
  /**
   * Distinct symbols of the file on this side.
   */
  count: number;
  /**
   * True for the first three files; only those list their `symbols`.
   */
  expanded: boolean;
  file: NodeId;
  /**
   * The best level among them.
   */
  level: ConfidenceLevel;
  path: string;
  symbols: CalledSymbol[];
}
/**
 * A symbol on the other end of a call.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "CalledSymbol".
 */
export interface CalledSymbol {
  /**
   * Call sites between the two symbols.
   */
  calls: number;
  /**
   * `NodeId` of the symbol; the file's top level (a call made outside any function) is the
   * file's own node.
   */
  id: NodeId;
  level: ConfidenceLevel;
  /**
   * 1-based line of the first call site.
   */
  line: number;
  name: string;
}
/**
 * A definition of a file, as the focus view lists it (`GET …/nodes/{id}/symbols`).
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "SymbolEntry".
 */
export interface SymbolEntry {
  callees: number;
  /**
   * Symbols that call it and symbols it calls, guesses left out.
   */
  callers: number;
  /**
   * The class a method belongs to.
   */
  container?: string | null;
  end_line: number;
  exported: boolean;
  kind: SymbolKind;
  /**
   * A SCIP-style symbol: `cartoline <manager> <package> <version> <descriptor>`, with the
   * file's first path as its namespace so a moved file keeps its symbols.
   */
  moniker: string;
  /**
   * The declaration's first characters on one line, secrets masked. Repo text: untrusted (F8).
   */
  signature: string;
  /**
   * 1-based lines of the whole definition.
   */
  start_line: number;
  /**
   * The symbol as a node: `parent` is its file, `path` the file's path at the date asked for.
   */
  symbol: Node;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Thread".
 */
export interface Thread {
  created_at: string;
  id: string;
  title: string;
  turns: AskTurn[];
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "AskTurn".
 */
export interface AskTurn {
  answer: Sentence[];
  at?: string | null;
  citations: Citation[];
  fact_hash: string;
  id: string;
  model?: string | null;
  question: string;
  stale: boolean;
  tool_calls: ToolCall[];
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Citation".
 */
export interface Citation {
  checked: boolean;
  commit?: string | null;
  handle: string;
  link?: LinkId | null;
  node?: NodeId | null;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ToolCall".
 */
export interface ToolCall {
  args: unknown;
  call_id: string;
  handles: string[];
  ms: number;
  rows: number;
  tool: McpToolName;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "TimelineDensity".
 */
export interface TimelineDensity {
  bin: Bin;
  bins: DensityBin[];
  /**
   * The repos `by_repo` counts, in that order (board G04 stacks by repo).
   */
  repos: RepoId[];
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "DensityBin".
 */
export interface DensityBin {
  /**
   * Commits per repo, in the order of `TimelineDensity.repos`; empty in a node's series.
   */
  by_repo: number[];
  commits: number;
  links_added: number;
  links_removed: number;
  start: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "TimelineMarker".
 */
export interface TimelineMarker {
  at: CommitRef;
  kind: MarkerKind;
  label: string;
}
/**
 * The retrieval inspector (AI-17): what a turn's model was given and what became of each row.
 * Stored with the turn when it ran, so it reads the same later.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "TurnContext".
 */
export interface TurnContext {
  blocks: ContextBlock[];
  /**
   * The token budget the findings were packed to; 0 when no model ran.
   */
  budget: number;
  handles: ContextHandle[];
  /**
   * Rows the packer or the budget left out, and rows past the handle cap.
   */
  left_out: number;
  messages: ContextMessage[];
  /**
   * The sentences the checker removed from the answer, with why. Empty on a turn stored before
   * removal existed.
   */
  removed?: RemovedSentence[];
  /**
   * The handles the packer ranked from.
   */
  seeds: string[];
  system: string;
  tokens: ContextTokens;
  tools: ContextTool[];
  ultra: boolean;
  usage?: Usage | null;
}
/**
 * One block of the prompt's findings, as the model saw it. Repo text: show it as text.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContextBlock".
 */
export interface ContextBlock {
  /**
   * The handle the block carries; none for the question.
   */
  handle?: string | null;
  label: string;
  /**
   * The block as sent, inside its delimiters, with the nonce replaced by `NONCE`.
   */
  text: string;
  tokens: number;
}
/**
 * One row of the evidence table, with how it got there and what became of it.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContextHandle".
 */
export interface ContextHandle {
  /**
   * The interval in which the object is true, in ms.
   */
  from: number;
  handle: string;
  id: string;
  kind: ContextHandleKind;
  label: string;
  outcome: HandleOutcome;
  /**
   * The tool that returned it, `pagerank` when the Ultra packer added it, or `engine` for a row the
   * graph engine linked itself.
   */
  reached_by?: string | null;
  /**
   * The packer's score; only for a row it added.
   */
  score?: number | null;
  to?: number | null;
}
/**
 * A message as sent, rebuilt from the stored parts; the nonce is `NONCE`.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContextMessage".
 */
export interface ContextMessage {
  content: string;
  role: string;
}
/**
 * A sentence the citation checker took out of an answer (AI-12). The answer carries none of
 * these; the retrieval inspector keeps them so a removal can be debugged.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "RemovedSentence".
 */
export interface RemovedSentence {
  /**
   * The citations it carried, each with the reason it was dropped. Empty for a sentence that
   * cited nothing, and on a turn stored before this was kept.
   */
  cites?: DroppedCitation[];
  text: string;
  /**
   * The rule it failed, in words.
   */
  why: string;
}
/**
 * A citation dropped with the sentence that relied on it, for the answer's removal notice.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "DroppedCitation".
 */
export interface DroppedCitation {
  /**
   * The handle as the model wrote it (`e3`); it may name no row of the turn.
   */
  handle: string;
  /**
   * Why it was dropped, worded to follow "but": "that citation is not in this turn's results",
   * "the sentence names X, which no cited handle stands for".
   */
  why: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContextTokens".
 */
export interface ContextTokens {
  /**
   * The estimate of what the first request held.
   */
  estimated: number;
  /**
   * What the provider said that request took, when it said.
   */
  reported?: number | null;
}
/**
 * A tool definition the model was given.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "ContextTool".
 */
export interface ContextTool {
  description: string;
  name: string;
}
/**
 * A reference that didn't resolve (IDX-22). `text` is the raw specifier: untrusted text (F8),
 * shown as text only.
 *
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Unresolved".
 */
export interface Unresolved {
  file: NodeId;
  line: number;
  /**
   * The file's path now, repo-prefixed as node paths are.
   */
  path: string;
  reason: string;
  text: string;
}
/**
 * This interface was referenced by `CartolineApi`'s JSON-Schema
 * via the `definition` "Version".
 */
export interface Version {
  version: string;
}
