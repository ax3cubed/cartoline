# Roadmap

This is the plan that took Cartoline from a prototype on demo data to a tool that maps real workspaces. It is split into seven stages, listed in the order they were built. Each stage has a "done when" line that says what has to be true before it counts as finished.

## Current status

- **Released:** v0.1.0 and v0.2.0 (2026-11-10). The interactive map on a bundled demo workspace, and bring-your-own-model answers for "Ask the map".
- **Released:** v0.3.0 (2026-12-21). The indexer, the CLI, the MCP server and Ask with a model: Cartoline maps your own repositories. See the [changelog](../CHANGELOG.md).
- **Released:** v0.3.1 (2026-12-22). Install fixes, and npm and crates.io publishing with trusted publishing.
- **Released:** v0.4.0 (2026-12-26). Rust imports.
- **Released:** v0.5.0 (2027-01-02). Java and C# imports, Ask on an installed Claude Code or Codex, a code and diff viewer, and a more readable WebGL map.

| Stage | Status |
| --- | --- |
| 1. Core indexer | Done in v0.3.0 |
| 2. Breadth | Done in v0.3.0 |
| 3. Real-data UI | Done in v0.3.0 |
| 4. Cross-service links | Done in v0.3.0 |
| 5. Symbols and calls | Done in v0.3.0 |
| 6. AI | Done in v0.3.0 |
| 7. Hardening | Done. Every large-repository row met its budget on three nightly runs (19 to 22 December 2026) |

Next, after v0.3.1: more languages. Rust imports shipped in v0.4.0, Java and C# in v0.5.0; C/C++ follows.

## Stage 1: Core indexer

A Rust CLI that:

- discovers the repositories in a workspace;
- walks first-parent git history once;
- parses each distinct file version once, with the extracted facts cached by git blob id;
- replays history to open and close link intervals, so every link has the commit that added it and the commit that removed it;
- writes one SQLite index file.

TypeScript and JavaScript imports come first.

**Done when:** one run of the CLI over a real TypeScript or JavaScript workspace produces a single SQLite index file in which every import link carries the commit that opened it and, where it was later removed, the commit that closed it.

The design has been tested by experiment on the public remotion repository (35,439 commits, 9,498 on the first-parent chain). The prototype replayed the whole history in a median of 4.6 seconds, about 330× faster than indexing every commit from scratch, and the result was identical to a from-scratch index at all 24 sampled commits. Those two numbers are the prototype's: it finds imports with a regular expression and resolves them with a candidate-list lookup, so it shows that the method is exact and scales, not how fast the product is. The Rust indexer, with a parser and oxc_resolver, is measured in [docs/research/phase1-indexer.md](research/phase1-indexer.md); its replay of the same history takes seconds, not milliseconds, because each resolution costs about 26 µs. The method, the numbers and the script are in [docs/research](research/README.md).

## Stage 2: Breadth

- Go, Python and PHP.
- Rename lineage, so a file that moves keeps its identity.
- One merged timeline across several repositories.
- Incremental updates, and correct handling of rewritten history.

**Done when:** a workspace that mixes these languages across several repositories indexes onto one timeline, a moved file keeps one identity across the move, new commits are picked up without a full re-index, and a rewritten history still yields a correct index.

## Stage 3: Real-data UI

- The app reads the index in place of the demo data.
- Level of detail: services, then modules, then files.
- Stored layout.
- WebGL rendering for large maps.

**Done when:** the app opens an index produced by the indexer, a large workspace opens at service level and expands to modules and files on demand, the layout is the same the next time the map is opened, and large maps render through WebGL.

## Stage 4: Cross-service links

- HTTP routes, events and tables matched across services.
- Contracts (OpenAPI, AsyncAPI, protobuf) ingested first.
- Evidence and a confidence level on every link.
- An override file for corrections.

**Done when:** HTTP, event and table links between services appear in the map, each with its evidence and a confidence level, contracts are used wherever they exist, and a wrong or missing link can be corrected in the override file.

## Stage 5: Symbols and calls

- Nodes below file level: symbols, and the calls between them.
- Optional SCIP import and export.

**Done when:** the index and the map include symbols and call links, and SCIP data can be imported and exported for those who want it.

## Stage 6: AI

- A provider registry.
- A tool-calling Ask agent with checked citations.
- Model-written summaries, off by default, with a local model suggested.
- An MCP server.

**Done when:** providers are configured through the registry, the Ask agent answers by calling graph tools and its citations are checked before an answer is shown, summaries can be switched on and stay off by default, and other tools can query the map through the MCP server.

## Stage 7: Hardening

- Fuzzing.
- Crash and fault injection.
- Performance gates in CI.
- Large-repository targets.

**Done when:** the indexer is fuzzed, crash and fault injection tests pass, CI fails a change that misses a performance gate, and the large-repository targets are met.

**Met:** the budgets in `bench/large-repos.toml`, on GitHub's runners. remotion indexes in 70 to 112 s against 120 s and peaks at 882 to 928 MB against 1 GB. IDX-28's 60 s for remotion is met on an Apple M4 only. Every row's budget is measured, and five rows pin their fact hash.

## Proposing changes to the roadmap

The roadmap is open to change. To propose one, [open an issue](https://github.com/ax3cubed/cartoline/issues/new/choose) with the feature request form and say:

- which stage it affects, or that it is a new stage;
- what you would add, remove or reorder;
- why, and what it would cost or delay.

Discussion happens on the issue. Once a change is agreed, this file is updated in a pull request that links back to it.

To work on a stage, see [CONTRIBUTING.md](../CONTRIBUTING.md).
