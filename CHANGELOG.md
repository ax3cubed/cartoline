# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html). While the version is 0.x, a minor release may contain breaking changes.

## [Unreleased]

## [0.5.0] - 2027-01-02

### Added

- A code viewer and a diff viewer. `View code` on a file in Details opens its source over the
  map, highlighted, with line numbers and `Go to symbol`; only the lines in view are loaded, so a
  file of several megabytes scrolls as fast as a small one. `Changes` lists the commits that changed
  the file, each with an inline or side-by-side diff. While the panel is open, picking a file on the
  map or in search opens it there. Impact lists every file a commit changed, binary and moved files
  included, and shows each one's diff.
- API: `GET …/diff` (a file at a commit against its first parent or another commit, as unified
  hunks), `GET …/commits/{sha}/files` and `GET …/nodes/{id}/versions`, all paged. `GET …/source`
  pages through files up to 8 MB and says which lines it sent in the `cartoline-lines`,
  `cartoline-total-lines` and `cartoline-truncated` headers, and which commit it read in
  `cartoline-commit`. A diff group too big for one answer goes on over the next pages.
- Index format 7 indexes file versions and paths by commit, so a commit's changed files are read
  by a seek, not a scan of the whole history (a 20k-file commit over 2M versions: 4.7 s of scans
  to 5 ms). A format 6 index is migrated on the next sync or serve; a format 6 binary still reads
  a format 7 index.
- Java imports: class, wildcard and static imports, resolved under each file's own source root
  (from its path and package) and the `src/main/java` and `src/test/java` of Maven and Gradle
  modules; a wildcard links to the package folder.
- C# `using` directives (global, static and aliases), resolved through each .csproj's root
  namespace: a namespace links to the folder that mirrors it, a type to its file.
- Ask on an installed agent: two built-in providers, `claude-cli` and `codex-cli`, run your own
  `claude` or `codex` command, signed in with your plan, as the model, so no API key is needed.
  Cartoline finds them on PATH and shows their version, "not installed", "not signed in" or
  "update needed" in Settings, `cartoline ai providers` and `cartoline doctor`, without reading
  their credential files. The agent gets no tools or MCP servers of its own, an empty private
  folder and an environment without API keys; it asks for Cartoline's read-only tools in text, and
  its answer goes through the citation checker. An agent that reports a tool of its own is
  stopped. Stop, a timeout or oversized output kills its whole process group. `local_only`
  refuses these providers, and summaries never use them. The run's `done` stats carry
  `spawn_ms` and `first_token_ms` for each round.
- WebGL map: hovering or selecting a node lights its links and neighbours and fades the rest, so
  a service with no links stands out. Zoomed out, links between two services (module level) or
  two modules (file level) draw as one line, width by count, and split into single links as you
  zoom in. Double click a node for its focus view; Back returns to the same camera.

### Changed

- WebGL map: links under 0.30 are hidden unless "Show weak links" is on in the legend, which now
  shows on the WebGL map too. At most 15,000 lines are drawn in all; the weakest fold into their
  group's line, and the map counts any link it leaves out. When most drawn links are from the
  last 30 days, their lime is softer.
- WebGL map: a plain click selects without moving the camera; search, pins and links still fly to
  the node. The level changes a little past each zoom mark, so it no longer flickers on a mark.
- The focus view shows the 40 most-linked neighbours on each side and counts the rest.

### Fixed

- `GET …/source` no longer answers an empty page when the first line asked for is over 64 KB: it
  sends that line cut at a character boundary, so a reader can page past it.
- Picking a concept or an operation in search on the map opens Concepts or Contracts instead of
  looking for a node with that id. Picking a symbol opens the file that defines it.
- The + and - keys zoom the WebGL map.
- Panning the WebGL map at file level no longer redraws every line on every frame.

## [0.4.0] - 2026-12-26

### Added

- Rust imports: `mod` declarations (with `#[path]`), `use` paths and `extern crate`, resolved
  through module files and the crates whose Cargo.toml is in the tree, cross-crate links included.

## [0.3.1] - 2026-12-21

### Changed

- The install steps add `brew trust ax3cubed/tap`, which Homebrew 7 needs before it installs from
  a third-party tap.
- The `cartoline-cli` crate and the Homebrew formula describe the product instead of the crate's
  internals.
- Releases publish to npm and crates.io with trusted publishing (OIDC) instead of stored tokens.

## [0.3.0] - 2026-12-21

The first release that maps your own repositories. Earlier releases ran the map on a bundled demo
workspace; this one adds the indexer, the command-line program, the MCP server and Ask with a model.
The first release on npm, crates.io and Homebrew.

### Highlights

- An indexer in Rust (`cartoline init`, `sync`, `status`). It reads each repository's first-parent
  history once, parses each distinct file version once and writes one SQLite index, in which every
  link records the commit that added it and the commit that removed it. Later syncs read only new
  commits; git hooks or an hourly schedule keep the index current.
- Imports in TypeScript, JavaScript, Go, Python and PHP, several repositories on one timeline,
  rename lineage, and rewritten history.
- Links across services: HTTP routes and calls (through OpenAPI and other specs, config and
  generated clients), events, tables and gRPC, each with its evidence and a confidence level
  (exact, likely or guessed). Corrections go in a committed `cartoline.overrides.yaml`, from the
  app or by hand. Subprocess adapters, sandboxed, read languages and frameworks with no built-in
  adapter.
- Symbols and calls below file level, line hunks, branch overlays, commit impact, SCIP import and
  export, coverage, entrypoints and architecture rules (`cartoline check`, `cartoline impact`).
- The app reads the index, served on 127.0.0.1 with a token by `cartoline open`, and draws large
  maps with WebGL.
- Ask: a tool-calling agent over the map whose citations are checked before an answer is shown.
  It works with no model, or with Anthropic, OpenAI, Gemini or any OpenAI-compatible endpoint,
  local or hosted. Keys go in the system keychain. Model summaries are off by default.
- An MCP server over stdio, or loopback HTTP with `--http`, with eight tools; `cartoline agents
  install` writes the configuration for the coding agents it finds, and a Claude Code plugin.
- Runs on macOS, Linux and Windows. On Windows, a rebuild started from another terminal is
  refused as busy while the app has a live page open on that workspace; close the app and
  retry.
- Hardening: fuzzing, crash and fault injection, performance gates in CI, accessibility checks,
  and signed, attested release archives for six targets.

### Added

- A native Gemini client for the built-in `google` provider: `streamGenerateContent` (v1beta) over the same hyper and rustls stack, outbound policy and keychain as the Anthropic and OpenAI clients. The key goes in the `x-goog-api-key` header, never the URL; tool calls, thought signatures and usage are read from the stream, and reasoning effort maps to `thinkingLevel`.
- Ask answers end their steps with "Checked citations against the index · N of M kept" (board G13). A run's `done` stats carry `kept`, `dropped` (each citation that fell with a removed sentence, and why) and `uncited`; a removed sentence in the inspector carries its citations too.
- `docs/research/bench.mjs`: experiments on the indexing method for one repository or a folder of repositories. It measures the full-history replay, times the baselines, and checks the result against a from-scratch index of sampled commits.
- `site/get-started.html`, a get-started page, and `site/cli.html`, the command reference, written by `cargo xtask docs` from the program's `--help` text. CI fails if the reference differs, if a command shown on the get-started page prints something else, or if a site link is broken (`scripts/check-site.mjs`).
- `site/research.html`: the research note as a page, with the model, ten measured results, prior work and limits.
- The map is back on live data (FE-06, FE-08): three layouts (Network, Adaptive, Ontology) from a tab control or keys 1, 2 and 3, with an animated morph between them (none under reduced motion); a focus view on one node (`#focus=`, Enter on a node, Esc to go back); a left rail of domains and services with pins; the KPI panel and the mounted sidebar; hover cards; drag and pan; clickable links that open the link inspector; a node and link context menu; and the table one key away (V).
- Small workspaces show their services and modules instead of one blob. Services group into domain bundles, "+N" aggregates expand in place, and one colour module (`components/map/domains.ts`) serves the map, the rail and the legend. Checks cover the colours, the model, the bundling and the layouts.
- Real opening, empty, no-match and failed states for the map. A failed index says whether it is damaged, written by a newer version, or unreachable, and offers the matching next step. The server now answers `index_damaged` and `index_too_new` (both 503) in place of one `index_unavailable`, and the app switches on the code, not on the message.
- The release pipeline publishes (SRV-27, SRV-28, HD-13). A `vX.Y.Z` tag builds, signs and install-tests every target, then, behind the protected `release` environment, creates the GitHub Release and publishes the npm packages (npm: `@ax3cubed/cartoline`), the crates (`cargo install cartoline-cli`, with the app embedded) and the Homebrew formula (`cartoline`). The product name is "cartoline" (ruling N1). CONTRIBUTING.md lists the one-time GitHub setup.

### Changed

- Import resolution now uses `oxc_resolver` 11.25.0. A file that no tsconfig lists, because `exclude` leaves it out or because it is a `.js` file without `allowJs`, still gets no tsconfig `paths`; 11.25 would otherwise give it the nearest tsconfig.
- Renamed from Cartograph to Cartoline: the command, crates (`cartoline-*`), npm packages, Homebrew formula, `CARTOLINE_*` environment variables, the home folder (`~/.cartoline`), HTTP headers (`Cartoline-State`, `Cartoline-Generation`), docs and site. Another code-mapping tool publishes as `cartograph`; the C mark stays and the wordmark is redrawn. Nothing had been published under the old name.
- Index format 6: each distinct fact payload is stored once, in a new `fact_payload` table, and `fact` points at it. On openai-node the index is 8% smaller (11% after a migration, which also vacuums). A format 5 index is migrated in place on the next sync or serve; a format 5 binary refuses a format 6 index and asks for an upgrade.
- The fact hash is v2: each fact enters it as the SHA-256 of its payload, not the payload, so it reads each distinct payload once (647 ms to 79 ms on openai-node). Hashes stored by earlier versions differ; a migration recomputes the stored one, and `cartoline verify` compares a format 5 index with a format 6 one by the same rules.
- The removal notice under an Ask answer, and the CLI's line after it, now read as on board G13: "1 citation was dropped. The model cited `<label>`, but `<why>`. The sentence that relied on it was removed." A removed sentence that cited nothing is counted on its own. The rule-4 reason for two unjoined nodes reads "…, and no cited link, path or commit joins them".
- The app builds as a static export to `out/` (FE-01), for the binary to embed and serve on loopback. `pnpm build` also writes `out/csp.json`, the SHA-256 hashes of each page's inline scripts. `pnpm check:export` checks the route list and the size budget (6 MB raw, 1.8 MB brotli) in CI.
- Fonts are vendored under `app/fonts/` (SIL OFL 1.1) and loaded with `next/font/local`, so the build needs no network.
- The app's types live in `lib/model.ts`; components no longer import types from `lib/workspace.ts` or `lib/demo/*` (FE-02).
- `docs/research/README.md` rewritten around the new measurements. The earlier claim that the speed comes from content addressing is corrected: it comes from processing only what each commit changed.
- The landing page's research figures now come from the new experiments.
- The WebGL map (above 2,000 drawn elements) has all three layouts. Network is the index's own plane; Adaptive and Ontology are laid out in it, at the level the board shows for big repositories: services and modules. Ontology fits the rings to the camera box; Adaptive relaxes services and modules with a force simulation held inside the box, and files follow their module. The graph morphs between layouts (no animation under reduced motion, or past 3,000 nodes). Service level shows domain names and bundles; each module has a "+N" button that opens its files in place. Adaptive is simulated once, on first use, from the workspace now; a very large workspace simulates at most 1,200 modules and the rest ride with their service.
- A Group by control (Domain or None) and a Last 30 days switch on the map bar, on both maps. The switch lights links added in the 30 days up to the date shown (not in compare). Links for the layout: `mode=network|adaptive|ontology` is an optional key in share links; links written before it still open.
- "Mark link as wrong" in the link menu opens the correction dialog directly when the line holds one link.
- Not restored from the earlier map: the keyboard walk through links is now arrow keys across nodes and links. A "+N" bundle opened on the WebGL map shows its files and their lines, but a line to a node outside the opened files draws to that node's module.

### Fixed

- Applying corrections no longer fails with `UNIQUE constraint failed: link.kind, link.src, link.dst` when two retargets from one file swap links or one moves into the slot another left. Undoing the last apply now sets every changed link aside before restoring it.
- `cartoline agents install` no longer crashes on a malformed TOML config that made `toml_edit` 0.25.21 panic; it now needs 0.25.22, which fixes it.
- On Windows, a rebuild or format migration no longer fails as busy while the app or an MCP server has the workspace open. The server closes its own idle readers before swapping the new index in and retries for a few seconds, and readers close connections idle for 5 seconds, so other processes let go too; if one still holds the file, the error says what to close.
- On Windows, the command-line program no longer shows paths with the `\\?\` prefix.
- A route pattern anchored with `$` whose segment is a format verb, such as `%d$`, now normalises to `/{}` instead of the literal `/%d`, so normalising twice gives the same template.
- On Linux, `cartoline serve` no longer slowly gains memory under load. SQLite and the parsers now share the server's allocator instead of glibc's, which kept their freed memory, and the allocator no longer asks for transparent huge pages, which kept partly used memory resident.
- YAML with deeply nested `[...]` or `{...}` no longer stalls parsing or indexing. The YAML scanner's work grows with the flow nesting on every token, so 22 KB of nested `{` took seconds and a 1 MB file would take hours. Flow nesting deeper than 128 levels, which the parser already refused afterwards, is now refused before parsing: `cartoline.yaml` and the overrides file fail with the line it starts on, an OpenAPI/AsyncAPI spec or deploy file (Kubernetes, Compose, Helm) is skipped as hostile like an over-deep JSON spec, and a `buf.yaml` or `pnpm-workspace.yaml` reads as naming nothing, as when it doesn't parse.
- The same commits give the same fact hash on a busy machine as on an idle one, so `cartoline verify` no longer reports a false mismatch between machines. The adapter query pass and the tree-sitter parse stopped at a wall-clock limit (250 ms, 2 s) and kept the facts found before it; on a loaded laptop that cut some passes short. Both limits now count tree-sitter's work instead.
- `cartoline index --rebuild` and migrations work on Windows again. Before renaming the new index into place they flush it to disk through a read-only handle, which Windows refuses ("Access is denied."), so every rebuild failed and left the old index as it was. The file is now opened for writing to flush it.
- `cartoline serve` no longer grows its heap with every sync on Linux. glibc's allocator kept each sync's freed memory in its per-thread arenas, so on remotion the heap climbed from 0.6 GB to 1.9 GB over the first ten minutes of syncs. The binary now uses mimalloc: the heap holds between 0.4 and 0.76 GB over 90 syncs, reads are about 20% faster, and a cold index of remotion takes 1:22 instead of 1:47 to 2:08 (peak resident memory 1.22 GB, up from 1.12 GB).
- A sync killed while SQLite copied its log into the index no longer leaves the index reported as damaged. The open check called a main file shorter than its header says "cut", but that is the normal state part way through a checkpoint, with the missing pages still in the `-wal`; a reader opening during a sync's checkpoint could hit it too. The check now reads the `-wal`'s committed frames as SQLite's recovery does and calls the file damaged only when they don't hold the missing pages.
- `cartoline mcp --http` keeps serving when whoever started it stops reading its stdout. It used to panic on the broken pipe while printing its second start-up line, and requests already waiting on its port were reset.
- The app server's guard (Host, Origin, token and the rest) reads a request's body, up to 64 KB and 1 s, before it refuses, as the MCP server does. A client that sends the body after the headers now reads its 401 or 403 instead of a connection reset.
- Map labels no longer cover each other. Service and module names (and the "+N" counts) are placed in order of importance, below, above, right or left of their dot, on a layer over every dot; a name with no free spot is left out, and the zoom line counts the names drawn.
- Adaptive no longer looks like Network on a dense workspace. On both maps, nodes are pulled together by their links and towards the middle, not held at their Network place. On the SVG map the camera steps back when the result outgrows the view.
- The 30-day highlight now shows the removed half: links live at the start of the window and gone at the date are drawn as coral dashed ghosts, on both maps, and the legend lists both colours. A link added and removed inside the window is not shown.
- The SVG map's Network layout is the plane stored at index time (I2), the one the WebGL map draws, so nodes keep their places while scrubbing and both maps agree. An index with no stored layout yet still gets a layout computed in the browser.

### Removed

- `docs/research/spike.mjs`, replaced by `bench.mjs`.
- `POST /api/ai` and its settings `CARTOLINE_AI_BASE_URL`, `CARTOLINE_AI_API_KEY` and `CARTOLINE_ALLOW_CLIENT_PROVIDER`. A static export has no server routes. Ask answers from the map until the binary serves model calls (FE-20).
- `pnpm start`; serve `out/` with any static server instead.

## [0.2.0] - 2026-11-10

### Added

- Bring-your-own-model answers for "Ask the map". The graph engine finds the evidence and a model of your choice words the answer, streamed into the same answer card with clickable file and commit references.
- Model picker in the composer: model per row, reasoning effort per column, and an ULTRA lever that sends the whole map as context.
- Model settings dialog: provider preset or custom base URL, API key, model list loaded from the provider, up to six models in the picker.
- `POST /api/ai`: one provider-neutral route for any OpenAI-compatible endpoint. It streams chat completions as plain text, lists a provider's models, and retries without `reasoning_effort` when a provider rejects it.
- Server settings `CARTOLINE_AI_BASE_URL`, `CARTOLINE_AI_API_KEY` and `CARTOLINE_ALLOW_CLIENT_PROVIDER`.
- Checks for the SSE parser, prompt assembly and evidence linking in `pnpm check`.
- Research note on the indexing method, content-addressed fact replay, with the experiment script that produced its numbers (`docs/research`).

### Changed

- `Answer` has an optional `by` field naming the model that worded it.
- The landing page (`site/`) now describes the finished product and has a research section in place of the roadmap. The README and `docs/ROADMAP.md` remain the record of what is built.

## [0.1.0] - 2026-11-10

First release. An interactive map running on a bundled demo workspace called `northwind`, hand-authored in `lib/workspace.ts`. There is no indexer yet, so real repositories cannot be loaded.

### Added

- Workspace model as an ontology (workspace → service → module → file) with a plain description on every node.
- Typed relationships (imports, calls, HTTP, events, database). Each one records the commit that added it and the commit that removed it.
- Several services in one map, with cross-service links drawn and counted.
- Network, Adaptive and Ontology layouts, with a morph between them.
- Focus view showing "Depends on" and "Used by" for the selected node.
- Time scrubber that steps commit by commit. Added links flash lime and removed links ghost coral.
- Side panel with links, cross-service links, churn, fan-in and fan-out, a trend chart, relationship changes and strongest links.
- Workspace tree, search, pins, a link-type filter and a minimum "used by" filter.
- "Ask the map": a deterministic graph engine that answers questions about the impact of a change, the path between two things, what changed since a date, and what something does. Answers cite the files and commits used as clickable evidence.
- `pnpm check`: assertions over the demo data and the Ask engine.

[Unreleased]: https://github.com/ax3cubed/cartoline/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/ax3cubed/cartoline/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/ax3cubed/cartoline/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/ax3cubed/cartoline/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/ax3cubed/cartoline/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/ax3cubed/cartoline/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/ax3cubed/cartoline/releases/tag/v0.1.0
