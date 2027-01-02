-- Index schema, format version 6 (IDX-03; v2 adds the repo's indexed commit, IDX-13; v3 adds lineage
-- across renames, rewrites, structure nodes, derived rows, coverage, layout and search, phase 3; v4
-- adds the cross-service tables, phase 4; v5 adds phase 5's tables: one block per item, each marked
-- XS-nn or IDX-nn; v6 stores each distinct fact payload once, in fact_payload).
-- Every table is STRICT. Everything that changes over time
-- is an interval [from_seq, to_seq) on the first-parent timeline; to_seq NULL means still open.
-- No triggers and no views: an index file is untrusted input (board G01).

CREATE TABLE meta (
  key TEXT PRIMARY KEY,
  value ANY NOT NULL
) STRICT, WITHOUT ROWID;

CREATE TABLE extractor (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  version TEXT NOT NULL,
  UNIQUE (name, version)
) STRICT;

-- indexed_commit and indexed_seq move in the same transaction as the rows they cover (IDX-13), so a
-- crash leaves a complete, earlier index. removed: dropped from the workspace (IDX-14).
CREATE TABLE repo (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  path TEXT NOT NULL,
  head BLOB,
  shallow INTEGER NOT NULL,
  indexed_commit BLOB,
  indexed_seq INTEGER,
  removed INTEGER NOT NULL DEFAULT 0
) STRICT;

-- The coverage totals at the run's end (IDX-22): live tracked files, those parsed (not skipped),
-- live import references and those that resolved (to a file, a package, a dependency or a built-in).
CREATE TABLE run (
  id INTEGER PRIMARY KEY,
  started_at INTEGER NOT NULL,
  finished_at INTEGER,
  writer_version TEXT NOT NULL,
  head BLOB,
  stats TEXT,
  files_total INTEGER,
  files_parsed INTEGER,
  imports_total INTEGER,
  imports_resolved INTEGER
) STRICT;

-- One row per first-parent step. time is the committer time; corrected_time is strictly increasing.
CREATE TABLE commits (
  seq INTEGER PRIMARY KEY,
  repo INTEGER NOT NULL REFERENCES repo (id),
  sha BLOB NOT NULL,
  time INTEGER NOT NULL,
  corrected_time INTEGER NOT NULL,
  author TEXT NOT NULL,
  summary TEXT NOT NULL
) STRICT;
-- One commit can sit in two repos (a fork, vendored history), so a sha is unique per repo only.
CREATE UNIQUE INDEX commits_repo_sha ON commits (repo, sha);
CREATE INDEX commits_sha ON commits (sha);
CREATE INDEX commits_time ON commits (corrected_time);

-- A file's lineage (IDX-18): a rename moves it to a new path, so one file can have several paths.
CREATE TABLE file (
  id INTEGER PRIMARY KEY,
  repo INTEGER NOT NULL REFERENCES repo (id)
) STRICT;

-- via: add, rename-exact or rename-similar; similarity in percent for a rename-similar row.
CREATE TABLE file_path (
  file INTEGER NOT NULL REFERENCES file (id),
  path TEXT NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER,
  via TEXT NOT NULL DEFAULT 'add',
  similarity INTEGER
) STRICT;
CREATE INDEX file_path_file ON file_path (file, from_seq);
CREATE INDEX file_path_path ON file_path (path);
-- The files a commit changed (format 7): a seek by seq, not a scan of every version.
CREATE INDEX file_path_seq ON file_path (from_seq, file);

CREATE TABLE file_version (
  file INTEGER NOT NULL REFERENCES file (id),
  blob BLOB NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX file_version_file ON file_version (file, from_seq);
CREATE INDEX file_version_from ON file_version (from_seq, file);
CREATE INDEX file_version_to ON file_version (to_seq, file) WHERE to_seq IS NOT NULL;

-- Facts per blob and extractor (format 6): which payload a blob's extractor produced. The
-- payload itself is in fact_payload, once per distinct content: a package.json whose resolution
-- fields didn't change, or a file edited below its imports, shares its payload with the versions
-- before it. payload_id has no REFERENCES clause on purpose: enforcing it would need an index on
-- fact (payload_id) for every delete, and the only deletes are the orphan sweeps of
-- `cartoline_store::facts::sweep`.
CREATE TABLE fact (
  blob BLOB NOT NULL,
  extractor INTEGER NOT NULL REFERENCES extractor (id),
  payload_id INTEGER NOT NULL,
  PRIMARY KEY (blob, extractor)
) STRICT, WITHOUT ROWID;

-- A fact payload, postcard-encoded and sorted (the parse extractors) or JSON (the adapters, tables
-- and SCIP rows). hash is its SHA-256, the dedup key and what the fact hash reads (hash v2), so the
-- hash never reads a payload's pages. Specifier strings are untrusted text (F8).
CREATE TABLE fact_payload (
  id INTEGER PRIMARY KEY,
  hash BLOB NOT NULL UNIQUE,
  payload BLOB NOT NULL
) STRICT;

-- kind: file, service, library or module (IDX-20). key names a structure node across runs and
-- rebuilds (`service:<repo>:<root>`, `module:<path>`). parent is the node one level up (a file's
-- module, a module's service); service is the top-level ancestor, so a scope's descendants are one
-- indexed lookup (SRV-08). detected_by is the C6 rule that found a service or library (the
-- detect_rule of board S04) and detect_source the file that rule read (XS-02). fan_in counts live inbound links at the last run (IDX-21).
CREATE TABLE node (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  file INTEGER REFERENCES file (id),
  key TEXT,
  name TEXT,
  parent INTEGER,
  service INTEGER,
  detected_by TEXT,
  detect_source TEXT,
  fan_in INTEGER NOT NULL DEFAULT 0,
  -- XS-11: the generator that made this file (orval, oapi-codegen, ...) at the last run, else NULL.
  generated TEXT
) STRICT;
CREATE INDEX node_file ON node (file);
CREATE UNIQUE INDEX node_key ON node (key);
CREATE INDEX node_parent ON node (parent);
CREATE INDEX node_service ON node (service);

-- When a service or module node exists: the union of its files' path intervals (IDX-20).
CREATE TABLE node_span (
  node INTEGER NOT NULL REFERENCES node (id),
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX node_span_node ON node_span (node);

CREATE TABLE link (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  src INTEGER NOT NULL REFERENCES node (id),
  dst INTEGER NOT NULL REFERENCES node (id),
  -- XS-05 confidence (begin): set when the link is written; NULL for kinds that carry no
  -- confidence (imports). level is exact, likely, guessed or weak; score is inside its band.
  level TEXT,
  score REAL,
  -- XS-05 confidence (end)
  -- XS-09 config (begin): the environments the link holds in, bit i for environment id i; NULL
  -- when it doesn't depend on one.
  envs INTEGER,
  -- XS-09 config (end)
  -- XS-12 corrections (begin): NULL for what the passes found, 'correction' when an entry of the
  -- overrides file decided it (level, score and dst are then the corrected values; the base ones
  -- are in correction_base).
  layer TEXT,
  -- XS-12 corrections (end)
  UNIQUE (kind, src, dst)
) STRICT;
CREATE INDEX link_dst ON link (dst) WHERE kind = 'http';

-- A link is live at step s when from_seq <= s AND (to_seq IS NULL OR to_seq > s).
CREATE TABLE interval (
  link INTEGER NOT NULL REFERENCES link (id),
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX interval_at ON interval (from_seq, to_seq, link);
CREATE INDEX interval_link ON interval (link);

-- Something noted on a commit, such as rename-limit when rename detection gave up (IDX-18).
CREATE TABLE note (
  seq INTEGER NOT NULL,
  kind TEXT NOT NULL,
  detail TEXT NOT NULL
) STRICT;
CREATE INDEX note_seq ON note (seq);

-- A rewritten history (IDX-19): the repo's old and new head, their merge base (NULL when none) and
-- the base's corrected time (`at`, where the timeline marks it). archived counts the intervals kept
-- in archived_interval, dropped the ones over the cap.
CREATE TABLE rewrite (
  id INTEGER PRIMARY KEY,
  repo INTEGER NOT NULL REFERENCES repo (id),
  old_head BLOB NOT NULL,
  new_head BLOB NOT NULL,
  base BLOB,
  at INTEGER,
  recorded_at INTEGER NOT NULL,
  archived INTEGER NOT NULL,
  dropped INTEGER NOT NULL
) STRICT;

-- Links that existed only in a history that was rewritten, keyed by the commits of that history.
CREATE TABLE archived_interval (
  rewrite INTEGER NOT NULL REFERENCES rewrite (id),
  link INTEGER NOT NULL REFERENCES link (id),
  from_sha BLOB NOT NULL,
  to_sha BLOB
) STRICT;
CREATE INDEX archived_interval_rewrite ON archived_interval (rewrite);

-- XS-02 host aliases (begin)
-- Host names that reach a service (C6, C7): compose service and container names, network aliases and
-- k8s Service names in their four forms. port is the one the host listens on (NULL: any). env_id
-- names the environment the file belongs to (NULL: every one; environments arrive with XS-09).
-- source is the file's path and blob_id the blob that says so; valid_from and valid_to are the
-- interval of that version of the file at that path, like every other row's.
CREATE TABLE host_alias (
  host TEXT NOT NULL,
  port INTEGER,
  env_id INTEGER,
  service_id INTEGER NOT NULL REFERENCES node (id),
  source TEXT NOT NULL,
  blob_id BLOB NOT NULL,
  valid_from INTEGER NOT NULL,
  valid_to INTEGER
) STRICT;
CREATE INDEX host_alias_host ON host_alias (host, valid_from);
CREATE INDEX host_alias_service ON host_alias (service_id);
-- XS-02 host aliases (end)

-- XS-09 config (begin)
-- Environments: the manifest's `environments:` and the ones file names imply (values-prod.yaml,
-- overlays/staging/, compose and .env.example are `local`). id is the bit the `link.envs` mask
-- uses, so at most 32; is_default marks the one the map shows when none is asked for.
CREATE TABLE environment (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  is_default INTEGER NOT NULL
) STRICT;
-- What a key is set to in an environment while (env_id NULL: every one), with the file and blob
-- that say so. value is stored only when it classifies as a locator (XS-10): a URL without
-- userinfo, query or fragment, host[:port] or a short identifier; value_kind is `locator`, or
-- `opaque` with a NULL value (a key whose value isn't kept, a Secret's keys).
CREATE TABLE config_value (
  key TEXT NOT NULL,
  env_id INTEGER REFERENCES environment (id),
  value TEXT,
  value_kind TEXT NOT NULL,
  source TEXT NOT NULL,
  blob_id BLOB NOT NULL,
  valid_from INTEGER NOT NULL,
  valid_to INTEGER
) STRICT;
CREATE INDEX config_value_key ON config_value (key, valid_from);
-- The key and value an HTTP link was resolved through, per environment, while that held.
CREATE TABLE link_config (
  link INTEGER NOT NULL REFERENCES link (id),
  env_id INTEGER NOT NULL REFERENCES environment (id),
  key TEXT NOT NULL,
  value TEXT NOT NULL,
  source TEXT NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX link_config_link ON link_config (link);
-- XS-09 config (end)

-- One row per derived artefact (B6, IDX-21): what it was built from. A run rebuilds an artefact only
-- when its key changes; AI output is marked stale instead.
CREATE TABLE derived (
  kind TEXT NOT NULL,
  scope TEXT NOT NULL,
  inputs_key BLOB NOT NULL,
  stale INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (kind, scope)
) STRICT, WITHOUT ROWID;

-- Per service, library and module at the last run (IDX-21): live modules and files below it, and
-- live links that leave it, enter it or stay inside.
CREATE TABLE scope_count (
  node INTEGER PRIMARY KEY REFERENCES node (id),
  modules INTEGER NOT NULL,
  files INTEGER NOT NULL,
  links_out INTEGER NOT NULL,
  links_in INTEGER NOT NULL,
  links_inside INTEGER NOT NULL
) STRICT;

-- An import that didn't resolve (IDX-22), while it was there. spec is untrusted text (F8), cut to
-- 512 bytes, with anything that looks like a secret masked (XS-10). XS-01 extends it to every
-- reference an adapter couldn't resolve: fact_kind is the kind of the fact (NULL for an import), raw
-- the reference as the source spells it, masked and cut the same way.
CREATE TABLE unresolved (
  file INTEGER NOT NULL REFERENCES file (id),
  spec TEXT NOT NULL,
  line INTEGER NOT NULL,
  stage TEXT NOT NULL,
  reason TEXT NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER,
  fact_kind TEXT,
  raw TEXT
) STRICT;
CREATE INDEX unresolved_at ON unresolved (from_seq, to_seq);
CREATE INDEX unresolved_file ON unresolved (file, spec);

-- Positions (IDX-25): a node's circle in the workspace's plane, from the run that placed it.
CREATE TABLE layout (
  node INTEGER NOT NULL REFERENCES node (id),
  x REAL NOT NULL,
  y REAL NOT NULL,
  r REAL NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX layout_node ON layout (node, from_seq);

-- Search (AI-15): names, split identifiers and paths, contentless (the text lives in node and
-- file_path), rowid = node id.
CREATE VIRTUAL TABLE search USING fts5 (
  name, split, path, docstring, summary,
  content = '', contentless_delete = 1, prefix = '2 3', tokenize = 'unicode61'
);
-- Substring matches of three or more characters over the same names and paths (SRV-09), what the
-- palette's `includes` did; rowid = node id.
CREATE VIRTUAL TABLE search_sub USING fts5 (
  name, path, content = '', contentless_delete = 1, tokenize = 'trigram'
);

-- ---- XS-23 owners: begin ----
-- The CODEOWNERS blob of a repo (the first of .github/, root, docs/, .gitlab/) over history, one
-- row per version: present from from_seq until to_seq (NULL: still).
CREATE TABLE codeowners (
  repo INTEGER NOT NULL REFERENCES repo (id),
  blob BLOB NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX codeowners_repo ON codeowners (repo, from_seq);

-- Who owns a file lineage while (last matching pattern wins). owner is untrusted text (F8): an
-- `@user`, an `@org/team` or an email, at most 256 bytes of [A-Za-z0-9._%+@/-]; pattern is the
-- CODEOWNERS pattern that matched, cut to 512 bytes. kind: team, person or email. Emails are
-- personal data: they stay in the index and are left out of reports.
CREATE TABLE ownership (
  file INTEGER NOT NULL REFERENCES file (id),
  owner TEXT NOT NULL,
  kind TEXT NOT NULL,
  pattern TEXT NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX ownership_file ON ownership (file, from_seq);
CREATE INDEX ownership_owner ON ownership (owner);
-- ---- XS-23 owners: end ----

-- XS-04 http links (begin)
-- The HTTP pass reads the interface facts (extractor `adapters`) with the file versions that hold
-- them: both lookups go by the index. Its links are `link` rows of kind http, its evidence rows
-- are the call site and the route site, its unresolved calls carry fact_kind http.call.
CREATE INDEX fact_extractor ON fact (extractor);
CREATE INDEX file_version_blob ON file_version (blob);
-- XS-04 http links (end)

-- >>> XS-01 (format 4): what a link stands on. One row per piece of source text, for a link (NULL
-- while it is only a fact). text is the source cut to 200 characters with secrets masked (XS-10);
-- kind is literal, template or inferred; extractor is `name@version`.
CREATE TABLE evidence (
  id INTEGER PRIMARY KEY,
  link INTEGER REFERENCES link (id),
  file INTEGER NOT NULL REFERENCES file (id),
  kind TEXT NOT NULL,
  text TEXT NOT NULL,
  start_line INTEGER NOT NULL,
  start_col INTEGER NOT NULL,
  end_line INTEGER NOT NULL,
  end_col INTEGER NOT NULL,
  extractor TEXT NOT NULL,
  -- XS-06 link detail (begin): `get /orders/{}`, the call or route this site stands for.
  operation TEXT
  -- XS-06 link detail (end)
) STRICT;
CREATE INDEX evidence_link ON evidence (link);
CREATE INDEX evidence_file ON evidence (file);
-- <<< XS-01

-- XS-08 contracts (begin)
-- OpenAPI and Swagger specs (the `manifest-openapi` facts of the spec files) with intervals. One
-- contract per spec file lineage; service is the node that owns it (the manifest's contracts[].service,
-- else the service whose root holds the file). An operation is a method on a path (base path
-- included, as written: path; with parameters as `{}`: template) over the time that version of the
-- spec had it. summary is cut to 200 characters and is untrusted text. fields is a JSON array of
-- {name, ty, required}. A binding joins an operation to code: handled_by (file is the route's),
-- consumes (file is the call's), or, with no operation, undocumented (a route of a service that has
-- a spec and is in none). Unresolved `$ref`s are `unresolved` rows of fact_kind openapi.ref.
CREATE TABLE contract (
  id INTEGER PRIMARY KEY,
  file INTEGER NOT NULL REFERENCES file (id),
  service INTEGER REFERENCES node (id),
  title TEXT NOT NULL,
  version TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'openapi'
) STRICT;
CREATE UNIQUE INDEX contract_file ON contract (file);
CREATE TABLE operation (
  id INTEGER PRIMARY KEY,
  contract INTEGER NOT NULL REFERENCES contract (id),
  method TEXT NOT NULL,
  path TEXT NOT NULL,
  template TEXT NOT NULL,
  operation_id TEXT,
  summary TEXT,
  line INTEGER NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX operation_contract ON operation (contract);
CREATE TABLE contract_schema (
  contract INTEGER NOT NULL REFERENCES contract (id),
  name TEXT NOT NULL,
  fields TEXT NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX contract_schema_contract ON contract_schema (contract);
CREATE TABLE binding (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  operation INTEGER REFERENCES operation (id),
  file INTEGER NOT NULL REFERENCES file (id),
  line INTEGER NOT NULL,
  template TEXT NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX binding_operation ON binding (operation);
CREATE INDEX binding_kind ON binding (kind, from_seq);
-- XS-08 contracts (end)

-- XS-19 spec versions (begin)
-- One row per distinct spec of a contract along first-parent history (the file lineage follows
-- renames): n counts from 1, seq is the commit where that spec came to be, spec_hash is the hash
-- of its canonical operations and schemas, blob is the root spec's blob (for a diff on request).
-- Only the breaking changes are kept (JSON array of {kind, subject, breaking, summary}), with the
-- number of all changes and a one-line summary built from the diff; full diffs are recomputed.
CREATE TABLE contract_version (
  contract INTEGER NOT NULL REFERENCES contract (id),
  n INTEGER NOT NULL,
  seq INTEGER NOT NULL,
  blob BLOB NOT NULL,
  spec_hash BLOB NOT NULL,
  changes INTEGER NOT NULL,
  breaking_count INTEGER NOT NULL,
  breaking TEXT NOT NULL,
  summary TEXT NOT NULL,
  PRIMARY KEY (contract, n)
) STRICT, WITHOUT ROWID;
-- XS-19 spec versions (end)
-- XS-11 generated clients (begin)
-- A function of a generated client that is an operation of a spec: found by the method and path
-- the function spells out, not by its name, so a regenerated client keeps its alias row. file is the
-- generated file, line the function's.
CREATE TABLE client_alias (
  operation INTEGER NOT NULL REFERENCES operation (id),
  file INTEGER NOT NULL REFERENCES file (id),
  symbol TEXT NOT NULL,
  line INTEGER NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX client_alias_operation ON client_alias (operation);
-- The names the files that import a generated client call, per blob (the `refs` adapters), made
-- when the client is found. A cache of the derived pass, not a fact: it is not in the fact hash.
CREATE TABLE blob_ref (
  blob BLOB PRIMARY KEY,
  version TEXT NOT NULL,
  payload BLOB NOT NULL
) STRICT, WITHOUT ROWID;
-- XS-11 generated clients (end)

-- XS-12 corrections (begin): the entries of cartoline.overrides.yaml and what each did. The index
-- is a cache of the file: apply rebuilds all three tables when the file's hash, or the links it
-- was applied to, change. id is the entry's position; src and dst are the nodes the ends of its
-- key bound to (a file lineage's node follows renames; NULL when an end is a whole service, binds
-- to several nodes or none); status is bound, stale (nothing live at the tip) or ambiguous; by and
-- at are the blame of the entry's first line, anchor_seq the step of the commit that added it (the
-- tip when it is not committed). key, reason and by are untrusted text (F8).
CREATE TABLE correction (
  id INTEGER PRIMARY KEY,
  line INTEGER NOT NULL,
  action TEXT NOT NULL,
  kind TEXT NOT NULL,
  key TEXT NOT NULL,
  src INTEGER,
  dst INTEGER,
  new_dst INTEGER,
  confidence TEXT,
  reason TEXT NOT NULL,
  anchor_seq INTEGER NOT NULL,
  status TEXT NOT NULL,
  links INTEGER NOT NULL,
  by TEXT,
  at INTEGER,
  -- The entry's content hash (Entry::fingerprint): with id, the entry's id in the API.
  fingerprint TEXT NOT NULL
) STRICT;
-- The base values of each link a correction changed, in the order they were changed (id), so
-- undo is the reverse; an added link has no base and is deleted on undo.
CREATE TABLE correction_base (
  id INTEGER PRIMARY KEY,
  link INTEGER NOT NULL UNIQUE REFERENCES link (id),
  correction INTEGER NOT NULL REFERENCES correction (id),
  added INTEGER NOT NULL,
  dst INTEGER NOT NULL,
  level TEXT,
  score REAL
) STRICT;
-- The intervals of a link a correction removed.
CREATE TABLE correction_interval (
  link INTEGER NOT NULL REFERENCES link (id),
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX correction_interval_link ON correction_interval (link);
-- XS-12 corrections (end)

-- XS-16 events (begin)
-- Channels are keyed by (broker, name): the kind of broker (kafka, amqp, bullmq, sqs, sns, nats,
-- redis) and the topic or queue as resolved. A row is a file that publishes to or subscribes to one
-- (role `publish` or `subscribe`) over an interval, and is the reverse index from a channel name to
-- both sides. Queue URLs are stored by queue name: no account id, no query string. An AsyncAPI spec
-- is a contract of kind `events`: its operations are `publish` and `subscribe` on a channel address,
-- seen from the application; bindings of kind `publishes` and `subscribes` join them to code. An
-- `event` link runs from the subscriber's file to the publisher's.
CREATE TABLE channel_edge (
  broker TEXT NOT NULL,
  name TEXT NOT NULL,
  role TEXT NOT NULL,
  file INTEGER NOT NULL REFERENCES file (id),
  line INTEGER NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER
) STRICT;
CREATE INDEX channel_edge_name ON channel_edge (name, broker);
CREATE INDEX channel_edge_file ON channel_edge (file);
-- XS-16 events (end)

-- XS-20 entrypoints (begin)
-- What starts work in a service: kind is http, event, job, cli, export or ui. uid names it across
-- rebuilds (a hash of kind, node and key); a row is one stretch it existed in, so an entrypoint
-- that went away and came back has two. node is the file it starts in (the handler, the
-- subscriber, the cron file, the bin's target, the page); name is what the view shows; key is what
-- tells links to it from other things in that file (`get /orders/{}` for a route, `broker\0channel`
-- for an event). reach is the number of nodes it reaches at HEAD (the only reach stored; any other
-- date is walked at query time) and is NULL for a stretch that has ended.
CREATE TABLE entrypoint (
  id INTEGER PRIMARY KEY,
  uid TEXT NOT NULL,
  kind TEXT NOT NULL,
  node INTEGER NOT NULL REFERENCES node (id),
  service INTEGER REFERENCES node (id),
  name TEXT NOT NULL,
  key TEXT NOT NULL,
  from_seq INTEGER NOT NULL,
  to_seq INTEGER,
  reach INTEGER
) STRICT;
CREATE INDEX entrypoint_uid ON entrypoint (uid);
CREATE INDEX entrypoint_at ON entrypoint (from_seq, to_seq);
-- The manifest's `clients:` that call an entrypoint's operation: callers outside the workspace.
CREATE TABLE entrypoint_client (
  uid TEXT NOT NULL,
  name TEXT NOT NULL
) STRICT;
CREATE INDEX entrypoint_client_uid ON entrypoint_client (uid);
-- XS-20 entrypoints (end)
-- XS-14 coverage (begin)
-- The six rows of the Coverage view: files, imports, calls, handlers, routes, consumers. A row's
-- gaps are the open `unresolved` rows of its fact_kind (files: file, imports: NULL, calls:
-- http.call, handlers: operation.handler, routes: http.route, consumers: operation.consumer),
-- counted once per (file, line, spec). coverage_total steps the total of the four cross-service
-- rows at each commit that changes it, so any date's figure comes from intervals; coverage_row is
-- the figure at the last run (a derived row, kind coverage), rebuilt when its inputs key changes.
CREATE INDEX unresolved_stage_reason ON unresolved (stage, reason);
CREATE INDEX unresolved_open ON unresolved (fact_kind) WHERE to_seq IS NULL;
CREATE TABLE coverage_total (
  row TEXT NOT NULL,
  seq INTEGER NOT NULL,
  total INTEGER NOT NULL,
  PRIMARY KEY (row, seq)
) STRICT, WITHOUT ROWID;
CREATE TABLE coverage_row (
  row TEXT PRIMARY KEY,
  seq INTEGER NOT NULL,
  done INTEGER NOT NULL,
  total INTEGER NOT NULL,
  unresolved INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
-- XS-14 coverage (end)

-- AI-19 secret hits (begin)
-- Which blobs the secret scanner (XS-10) has read, so each is scanned once (B6), and what it found:
-- the rule and a masked preview, never the value. S06 lists them with the blob's path.
CREATE TABLE secret_blob (
  blob BLOB PRIMARY KEY,
  version TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE secret_hit (
  blob BLOB NOT NULL,
  rule TEXT NOT NULL,
  preview TEXT NOT NULL,
  PRIMARY KEY (blob, rule, preview)
) STRICT, WITHOUT ROWID;
-- AI-19 secret hits (end)

-- XS-25 symbols (begin)
-- The definitions and references of each source blob (the `symbols` adapters), one row per blob and
-- adapter version: payload is the postcard of `cartoline_facts::symbols::FileSymbols`. Like
-- `blob_ref` it is a cache of a derived pass, not a fact: it is not in the fact hash. Calls are not
-- stored. A call is resolved on request from the defs, refs and import links at the date asked
-- for, which is cheaper than intervals for every call of every commit (decision of XS-25; the
-- ignored remotion test measures both).
CREATE TABLE symbol_blob (
  blob BLOB PRIMARY KEY,
  version TEXT NOT NULL,
  defs INTEGER NOT NULL,
  refs INTEGER NOT NULL,
  payload BLOB NOT NULL
) STRICT, WITHOUT ROWID;
-- The reverse index of the names: which blobs define (defs) and call or use (refs) a name, how
-- many times. Callers of a symbol are found from the blobs that use its name, then resolved.
CREATE TABLE symbol_name (
  name TEXT NOT NULL,
  blob BLOB NOT NULL,
  defs INTEGER NOT NULL,
  refs INTEGER NOT NULL,
  PRIMARY KEY (name, blob)
) STRICT, WITHOUT ROWID;
CREATE INDEX symbol_name_blob ON symbol_name (blob);
-- XS-25 symbols (end)

-- IDX-29 hunks (begin)
-- The line ranges a commit changed in a file, as `git diff --first-parent -U0` gives them (never
-- the diff text). Numbers are git's: 1-based starts, and for an empty range the line before it
-- (0 at the top). An added file is one hunk 0,0 -> 1,n; a deleted one 1,n -> 0,0. Text files of at
-- most 1 MB only, at most 200 hunks per file and commit.
CREATE TABLE hunk (
  seq INTEGER NOT NULL,
  file_id INTEGER NOT NULL REFERENCES file (id),
  old_start INTEGER NOT NULL,
  old_len INTEGER NOT NULL,
  new_start INTEGER NOT NULL,
  new_len INTEGER NOT NULL,
  PRIMARY KEY (seq, file_id, new_start, old_start)
) STRICT, WITHOUT ROWID;
-- IDX-29 hunks (end)

-- IDX-24 branch overlays (begin)
-- A branch overlay is what a ref's first-parent commits after its merge base with the indexed
-- branch change in the import and package links, so "main as of base_seq plus the overlay" is the
-- links of a from-scratch index of the ref's head. base is the merge base's sha and base_seq its
-- step on the timeline; head is the commit the overlay covers and steps how many commits lie
-- between. ref is untrusted text, as the user gave it. used is a counter, bumped on every use; the
-- smallest is evicted past 20 overlays per repo. The rows are a cache: deleting any is safe, and
-- the next request makes them again.
CREATE TABLE branch (
  id INTEGER PRIMARY KEY,
  repo INTEGER NOT NULL REFERENCES repo (id),
  ref TEXT NOT NULL,
  head BLOB NOT NULL,
  base BLOB NOT NULL,
  base_seq INTEGER NOT NULL,
  steps INTEGER NOT NULL,
  used INTEGER NOT NULL,
  UNIQUE (repo, ref)
) STRICT;
-- The overlay's own steps: n counts from 1 along the ref's first-parent chain after the base.
CREATE TABLE overlay_commit (
  branch INTEGER NOT NULL REFERENCES branch (id),
  n INTEGER NOT NULL,
  sha BLOB NOT NULL,
  time INTEGER NOT NULL,
  author TEXT NOT NULL,
  summary TEXT NOT NULL,
  PRIMARY KEY (branch, n)
) STRICT, WITHOUT ROWID;
-- A link (kind import or package, between two tracked paths, `dir/` for a Go package folder) over
-- the overlay's steps: mask 0 opens it during [from_n, to_n) (to_n NULL: through the head); mask 1
-- hides a link main has at base_seq (link is its id) during [from_n, to_n). Step 0 is the base.
CREATE TABLE overlay_interval (
  branch INTEGER NOT NULL REFERENCES branch (id),
  kind TEXT NOT NULL,
  src TEXT NOT NULL,
  dst TEXT NOT NULL,
  link INTEGER REFERENCES link (id),
  mask INTEGER NOT NULL,
  from_n INTEGER NOT NULL,
  to_n INTEGER
) STRICT;
CREATE INDEX overlay_interval_branch ON overlay_interval (branch, from_n);
-- IDX-24 branch overlays (end)

-- XS-27 scip (begin)
-- Where each SCIP symbol is defined: one row per definition occurrence in an imported document, with
-- the blob the document was attached to. The occurrences themselves are `fact` rows of the extractor
-- `scip:<tool>`; this is their reverse index, so a reference finds its definition. Like
-- `symbol_blob` it is derived and not in the fact hash; importing a blob again replaces its rows.
CREATE TABLE scip_def (
  symbol TEXT NOT NULL,
  blob BLOB NOT NULL,
  line INTEGER NOT NULL,
  col INTEGER NOT NULL,
  PRIMARY KEY (symbol, blob, line, col)
) STRICT, WITHOUT ROWID;
CREATE INDEX scip_def_blob ON scip_def (blob);
-- XS-27 scip (end)

-- XS-29 schema mismatch (begin)
-- Where a handler's declared response type disagrees with the spec's response schema, at the last
-- run. schema_check has one row per operation that was checked, keyed by the contract file and the
-- operation's template (operation ids are rebuilt with the contracts): spec_hash is the contract's
-- latest canonical spec hash, handler_blob the handler file's blob, and inputs the hash of those
-- two, the blobs of its consuming calls, the blobs of the files `deps` (a JSON array of file ids)
-- gave its types, and the readers' version, so a row is rebuilt only when one of them changed. file is the handler's file,
-- route its binding's template, symbol the handler function (untrusted text), line its first line. schema_mismatch has a row per finding: kind is
-- removed (the handler still returns a field the spec's history removed), extra (a field the spec
-- never had) or missing (a required field the handler lacks); field is the dotted path from the
-- response schema; callers is a JSON array of {file, line, symbol} that read a removed field on the
-- typed response of the operation's client call. Rows are untrusted text (F8).
CREATE TABLE schema_check (
  contract_file INTEGER NOT NULL REFERENCES file (id),
  template TEXT NOT NULL,
  spec_hash BLOB NOT NULL,
  handler_blob BLOB NOT NULL,
  inputs BLOB NOT NULL,
  deps TEXT NOT NULL,
  file INTEGER NOT NULL REFERENCES file (id),
  route TEXT NOT NULL,
  symbol TEXT NOT NULL,
  line INTEGER NOT NULL,
  PRIMARY KEY (contract_file, template)
) STRICT, WITHOUT ROWID;
CREATE INDEX schema_check_file ON schema_check (file, route);
CREATE TABLE schema_mismatch (
  contract_file INTEGER NOT NULL REFERENCES file (id),
  template TEXT NOT NULL,
  schema TEXT NOT NULL,
  field TEXT NOT NULL,
  kind TEXT NOT NULL,
  level TEXT NOT NULL,
  detail TEXT NOT NULL,
  callers TEXT NOT NULL,
  PRIMARY KEY (contract_file, template, schema, field)
) STRICT, WITHOUT ROWID;
-- XS-29 schema mismatch (end)

-- XS-28 concepts (begin)
-- The decisions of the concepts section of cartoline.overrides.yaml, as the last apply read
-- them (later entries for a concept win): concept is the id the API gives (a normalised name, or
-- two joined by ~), decision keep_separate or same_concept. A cache of the file, rebuilt with the
-- corrections. Concepts themselves are not stored: they are grouped from the facts on request.
CREATE TABLE concept_decision (
  concept TEXT PRIMARY KEY,
  decision TEXT NOT NULL,
  reason TEXT NOT NULL
) STRICT, WITHOUT ROWID;
-- XS-28 concepts (end)

-- ---- AI-21 summaries: begin ----
-- A model's plain description of a service, module or file (AI-21). Untrusted text (F8): shown
-- with the "Written by a model" chip, never put in a tool description, MCP instructions or
-- CARTOLINE.md. The inputs key and stale flag are the node's `derived` row of kind `summary`;
-- cache/summaries.db keeps the text by key, so a rebuild's empty table is refilled with no model
-- call. input_count is the files it was written from.
CREATE TABLE summary (
  node INTEGER PRIMARY KEY REFERENCES node (id),
  text TEXT NOT NULL,
  model TEXT NOT NULL,
  input_count INTEGER NOT NULL,
  written_at INTEGER NOT NULL
) STRICT;
-- ---- AI-21 summaries: end ----
