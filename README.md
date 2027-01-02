<p align="center"><img src="brand/cartoline-mark-light.svg#gh-light-mode-only" width="88" alt="Cartoline"><img src="brand/cartoline-mark-dark.svg#gh-dark-mode-only" width="88" alt="Cartoline"></p>

<h1 align="center">Cartoline</h1>

<p align="center">A codebase map that reduces how deep you have to read to understand a system.</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-MIT-blue.svg" alt="Licence: MIT"></a>
  <a href="https://github.com/ax3cubed/cartoline/actions/workflows/ci.yml"><img src="https://github.com/ax3cubed/cartoline/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
  <a href="CONTRIBUTING.md"><img src="https://img.shields.io/badge/PRs-welcome-brightgreen.svg" alt="PRs welcome"></a>
</p>

> [!NOTE]
> **Status: v0.3.0, the first release that maps your own repositories.** It runs entirely on your machine: it reads your repositories' git history, writes an index to its own folder and serves the app on 127.0.0.1. The [roadmap](docs/ROADMAP.md) lists what is done and what is next.

![The Network layout showing six services and the links between them](site/assets/screens/network.png)

## What it does

Cartoline models a workspace as an ontology: workspace → service → module → file → symbol. The relationships between nodes are typed (imports, calls, HTTP, events, tables, gRPC), and each one records the commit that added it and the commit that removed it. That history lets you scrub the map through time. Several repositories sit on one map and one timeline, and links that cross a service boundary carry their evidence and a confidence level: exact, likely or guessed.

It is built for two readers:

- A developer new to a codebase, asking what a thing is, what it touches and why it changed.
- A lead or architect reviewing coupling across services and how dependencies drift over time.

What you get:

- **An index of your history.** `cartoline init` finds the repositories, indexes their first-parent history once, and later syncs read only new commits. TypeScript, JavaScript, Go, Python, PHP, Rust and Java are built in; a sandboxed [subprocess adapter](site/adapters.html) reads anything else.
- **The map.** Network, Adaptive and Ontology layouts with a morph between them, a focus view, a time scrubber, a side panel of metrics, and WebGL for large workspaces. On a large map, hover or select a node to light its links and fade the rest, zoom in to split bundled links into single ones, and double click a node for its focus view.
- **Code and diffs.** Open any file's source over the map, or its diff at any commit, inline or side by side. Large files page in as you scroll.
- **Corrections.** Fix a wrong link in the app or in a committed `cartoline.overrides.yaml`, with a reason. `cartoline check` fails CI on a stale correction or a broken architecture rule.
- **Impact.** `cartoline impact` says what a branch, a commit range or your uncommitted changes would affect, across services.
- **Ask the map.** An agent that answers by calling graph tools and checks its citations before it shows an answer. It works with no model, or with a model you choose: Anthropic, OpenAI, Gemini, or any OpenAI-compatible endpoint, local or hosted. Keys stay in your system keychain. If you use Claude Code or the Codex CLI, Ask can run your installed `claude` or `codex` with your own plan instead of an API key ([how](site/get-started.html#ask)).
- **MCP.** Coding agents query the map through eight tools over stdio, or loopback HTTP. `cartoline agents install` sets them up.

Nothing needs an account or a server. The only commands that contact another host are `sync --fetch` and Ask, when you choose a hosted model.

## Screenshots

**Ontology layout.** The workspace as a hierarchy of services, modules and files.

![Ontology layout](site/assets/screens/ontology.png)

**Focus view.** What the selected node depends on, and what uses it.

![Focus view](site/assets/screens/focus.png)

**Ask the map.** Answers cite the files and commits they came from.

![Ask the map](site/assets/screens/ask.png)

**Time scrubber.** Step through commits and watch links appear and disappear.

![Time scrubber](site/assets/screens/timeline.png)

## Install

```sh
brew trust ax3cubed/tap               # Homebrew 7 and later
brew install ax3cubed/tap/cartoline   # macOS and Linux
npm install -g @ax3cubed/cartoline    # any platform with Node
cargo install cartoline-cli --locked  # from source, with the app embedded
```

Each release archive is signed with keyless cosign and attested (`gh attestation verify <archive> --repo ax3cubed/cartoline`). The macOS binaries are not notarised, so on a Mac use Homebrew, npm or cargo rather than a browser download.

## Quick start

Go to the folder that holds your repositories:

```sh
cartoline init      # find the repositories, write cartoline.yaml, build the first index
cartoline open      # serve the map on 127.0.0.1 and open the browser
```

`cartoline hooks install` keeps the index current after each commit. [Get started](site/get-started.html) walks through the rest, and the [command reference](site/cli.html) lists every command.

### Use it from Claude Code

With the `cartoline` binary on your PATH, add the plugin. It gives a session the eight MCP tools
over your local index and a one-line freshness note at start. Nothing leaves your machine.

```
/plugin install cartoline --marketplace ax3cubed/cartoline
```

On Claude Code before 2.1.275, run `/plugin marketplace add ax3cubed/cartoline` first, then
`/plugin install cartoline@cartoline`.

## Develop

You need Node 22 or newer, pnpm 11, and Rust through rustup (the version is pinned in `rust-toolchain.toml`).

```sh
git clone https://github.com/ax3cubed/cartoline.git
cd cartoline
pnpm install
pnpm build                                        # the binary embeds the app
cargo install --path crates/cartoline-cli --locked
```

`pnpm dev` runs the app on http://localhost:3000 against the bundled demo workspace. [CONTRIBUTING.md](CONTRIBUTING.md) lists the checks CI runs.

## Project layout

| Path | Contents |
| --- | --- |
| `crates/` | The Rust workspace: discovery, git, parsing, facts, the index and store, queries, the API, the server and the CLI |
| `app/`, `components/`, `lib/` | The Next.js app, built as a static export the binary serves |
| `plugins/` | The Claude Code plugin |
| `fuzz/`, `bench/`, `e2e/` | Fuzz targets, benchmarks and the browser tests |
| `site/` | The landing page and the reference pages |
| `docs/` | The [roadmap](docs/ROADMAP.md), the [architecture](docs/architecture.html), the [decisions](docs/decisions.html) and the [research](docs/research/README.md) behind the indexing method |

## Contributing

Contributions are welcome at every stage of the roadmap. Read [CONTRIBUTING.md](CONTRIBUTING.md) for setup, the checks to run and the conventions the project follows. Everyone taking part is expected to follow the [Code of Conduct](CODE_OF_CONDUCT.md). To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Support the project

If Cartoline is useful to you, any of these helps:

- [Buy me a coffee](https://buymeacoffee.com/adeolaakin5).
- Star the [repository](https://github.com/ax3cubed/cartoline).
- Share it with someone who is finding their way around a large codebase.
- Contribute code, a bug report or an idea. Start with [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

[MIT](LICENSE). Copyright (c) 2026 The Cartoline Authors.
