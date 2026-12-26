# multi-repo

`multi-repo` is a command-line tool for keeping a collection of Git
repositories synchronized and searching all of them at once.

It can:

- discover repositories from GitHub, GitHub Enterprise, Bitbucket Server/Data
  Center 8.19, or a TOML manifest;
- clone, fetch, and safely fast-forward repositories without overwriting local
  work;
- automatically identify Python, Go, and Rust repositories; and
- search every repository in parallel with ripgrep-compatible matching.

`multi-repo` supports macOS and Linux.

## Install

Install [Git](https://git-scm.com/), then install the latest release on macOS or
Linux with:

```console
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/RasmusNygren/multi-repo/releases/latest/download/multi-repo-installer.sh | sh
```

Prebuilt archives and SHA-256 checksums for x86-64 and ARM64 are also available
on the [releases page](https://github.com/RasmusNygren/multi-repo/releases).
These installations do not require Rust.

Copies installed with the command above can later be updated to the latest
release with `multi-repo self update`.

To build from source, install Rust 1.95 or newer, then install the latest
release from [crates.io](https://crates.io/crates/multi-repo):

```console
cargo install --locked multi-repo
```

To build the unreleased `main` branch instead, run:

```console
cargo install --locked --git https://github.com/RasmusNygren/multi-repo multi-repo
```

## Quick start

Create a directory for the workspace:

```console
mkdir -p ~/multi-repo-workspace
cd ~/multi-repo-workspace
```

Create `.multi-repo.toml`, replacing the token and organization with your own:

```toml
[[source]]
name = "github"
kind = "github"
token = "your-github-token"
include = ["your-org/*"]
```

The token must be able to list the repositories you want to manage.
Alternatively, [load the token from an environment variable](#credentials).

Synchronize the workspace and search it:

```console
multi-repo sync
multi-repo list
multi-repo grep 'TODO|FIXME'
```

Repositories are cloned into `repos/`. Authentication for cloning and fetching
is handled by Git, independently of the API token used for discovery. The
default clone protocol is SSH, so make sure your SSH key works with GitHub or
set `clone_protocol = "https"` and configure a Git credential helper.

## Common tasks

Preview changes to the repository inventory without modifying state or working
trees:

```console
multi-repo sync --dry-run
```

Search selected repositories, tags, or paths:

```console
multi-repo grep TODO --repo 'github/your-org/*'
multi-repo grep -F 'edition = "2024"' --tag rust -g Cargo.toml
multi-repo grep error -C 2 -- src tests
```

Every successful sync detects Python, Go, and Rust projects from files tracked
on the fetched default branch. Detected repositories receive `language:python`,
`language:go`, or `language:rust` tags and can be selected like any explicitly
configured tag:

```console
multi-repo list --tag language:python
multi-repo grep TODO --tag language:go
```

A repository can receive more than one language tag. Dependency directories
such as `vendor`, `.venv`, and `target` do not affect detection. Each language
requires both a project marker and a matching source file: `go.mod` and `.go`,
Python project metadata and `.py`, or `Cargo.toml` and `.rs`.

Show recent commits from every repository as one timeline, newest first:

```console
multi-repo log --since 2026-09-01
multi-repo log --since '2 weeks ago' --author alice --tag language:rust
multi-repo log --since 2026-09-01 --until 2026-10-01 --json
```

Review repositories that disappeared from their source, then remove those that
are safe to delete:

```console
multi-repo list --all
multi-repo prune --dry-run
multi-repo prune
```

Synchronization always fetches existing repositories. It fast-forwards the
checked-out branch only when the working tree is clean, the checked-out branch
is the recorded default branch, and that branch is strictly behind its remote.
Dirty, divergent, detached, and feature-branch working trees are left as they
are.

Repositories that disappear from a source become inactive but are not deleted
by `sync`. `prune` deletes only inactive Git working trees with no tracked or
non-ignored untracked changes, local-only branch commits, stashes, or linked
worktrees.

Pruning also preserves local-only commits on a detached HEAD and rejects
repository paths that resolve outside `repos/`. Removing a source from the
configuration deactivates its repositories unless another source still keeps
them active. A failed discovery retains that source's existing inventory.

## Configuration reference

Commands look for the nearest `.multi-repo.toml` in the current directory or
one of its parents. Use the global `--config PATH` option to select a different
file.

Unknown settings are rejected. Relative paths and `~/` paths are resolved from
the directory containing the configuration file. Unless `root` is set, that
directory is also the workspace root.

### Workspace settings

| Setting | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `root` | path | no | configuration directory | Directory that contains `repos/` and `.multi-repo/`. |
| `[[source]]` | array of tables | no | `[]` | Repository discovery sources. See the source types below. |
| `[[repo]]` | array of tables | no | `[]` | Repositories declared directly in the workspace configuration. |

Source names must be unique, must be a single safe path component, and cannot
be `workspace`, which is reserved for directly declared repositories.

Set `fetch_all_branches = true` on a source to fetch all branches as
`origin/<branch>` and prune deleted remote-tracking branches. The next sync also
updates existing single-branch clones, so `git switch <branch>` creates a local
branch that tracks `origin/<branch>`. If multiple
active sources discover the same repository, enabling it on any source is
enough. Direct `[[repo]]` entries fetch only their default branch. This setting
does not change which working-tree branches sync may update.

### GitHub source

```toml
[[source]]
name = "github"
kind = "github"
token_env = "GITHUB_TOKEN"
include = ["acme/*"]
```

| Setting | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `name` | string | yes | — | Unique source name. Repository IDs begin with this value. |
| `kind` | string | yes | — | Must be `"github"`. |
| `fetch_all_branches` | boolean | no | `false` | Clone and fetch all branches from `origin`, including for existing single-branch clones. |
| `api_url` | URL | no | `"https://api.github.com"` | REST API base URL. Set this for GitHub Enterprise. |
| `token` | string | conditionally | — | Inline API token. Exactly one of `token` and `token_env` is required. |
| `token_env` | string | conditionally | — | Name of an environment variable containing the API token. Exactly one of `token` and `token_env` is required. |
| `clone_protocol` | string | no | `"ssh"` | Clone URL to use: `"ssh"` or `"https"`. |
| `include` | array of globs | no | `[]` | Include matching `owner/repository` names. An empty list includes all names. |
| `exclude` | array of globs | no | `[]` | Exclude matching `owner/repository` names after applying `include`. |
| `include_forks` | boolean | no | `false` | Include forked repositories. |
| `include_archived` | boolean | no | `false` | Include archived repositories. |
| `include_private` | boolean | no | `true` | Include private repositories. |
| `tags` | array of strings | no | `[]` | Tags added to every repository discovered by this source. |

GitHub repositories receive IDs in the form
`<source-name>/<owner>/<repository>`.

### Bitbucket Server source

```toml
[[source]]
name = "bitbucket"
kind = "bitbucket-server"
base_url = "https://bitbucket.example.com"
token_env = "BITBUCKET_TOKEN"
projects = ["PLATFORM"]
```

| Setting | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `name` | string | yes | — | Unique source name. Repository IDs begin with this value. |
| `kind` | string | yes | — | Must be `"bitbucket-server"`. |
| `fetch_all_branches` | boolean | no | `false` | Clone and fetch all branches from `origin`, including for existing single-branch clones. |
| `base_url` | URL | yes | — | Bitbucket Server or Data Center base URL. |
| `token` | string | conditionally | — | Inline HTTP access token used as a bearer token. Exactly one of `token` and `token_env` is required. |
| `token_env` | string | conditionally | — | Name of an environment variable containing the HTTP access token. Exactly one of `token` and `token_env` is required. |
| `clone_protocol` | string | no | `"ssh"` | Clone URL to use: `"ssh"` or `"https"`. |
| `projects` | array of strings | no | `[]` | Project keys to query. An empty list discovers every readable repository. |
| `include` | array of globs | no | `[]` | Include matching `PROJECT/repository` names. An empty list includes all names. |
| `exclude` | array of globs | no | `[]` | Exclude matching `PROJECT/repository` names after applying `include`. |
| `include_archived` | boolean | no | `false` | Include archived repositories. |
| `tags` | array of strings | no | `[]` | Tags added to every repository discovered by this source. |
| `ca_bundle` | path | no | system trust store | PEM-encoded CA certificate to add when connecting to the Bitbucket API. |

Bitbucket repositories receive IDs in the form
`<source-name>/<project>/<repository>`.

### Manifest source

Use a manifest only when the repository list is generated or shared separately
from the workspace configuration. For a hand-maintained list, put `[[repo]]`
entries directly in `.multi-repo.toml` instead.

```toml
[[source]]
name = "catalog"
kind = "manifest"
path = "repos.toml"
```

| Setting | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `name` | string | yes | — | Unique source name. Repository IDs begin with this value. |
| `kind` | string | yes | — | Must be `"manifest"`. |
| `fetch_all_branches` | boolean | no | `false` | Clone and fetch all branches from `origin`, including for existing single-branch clones. |
| `path` | path | yes | — | Path to the TOML manifest. |
| `tags` | array of strings | no | `[]` | Tags added to every repository in the manifest. |

The manifest uses the same `[[repo]]` format as the workspace configuration:

```toml
[[repo]]
id = "acme/widget"
url = "git@github.com:acme/widget.git"
default_branch = "main"
tags = ["rust", "service"]
```

Manifest repository IDs are prefixed with the source name. Relative local
repository URLs in a manifest are resolved from the manifest's directory.

### Repository settings

Repositories may be declared directly in `.multi-repo.toml` or inside a
manifest.

| Setting | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `id` | string | yes | — | Unique, safe relative path used as the repository ID. Empty, absolute, current-directory, parent-directory, and backslash components are rejected. |
| `url` | string | yes | — | SSH URL, HTTPS URL, or local repository path passed to Git. |
| `default_branch` | string | no | detected after clone | Branch eligible for automatic fast-forward updates. |
| `tags` | array of strings | no | `[]` | Tags used by `--tag` filters. Manifest-source tags are combined with these tags. |

Directly declared repositories keep their configured IDs, live under
`<root>/repos/<id>`, and belong to the reserved `workspace` source.

### Credentials

`token_env` is recommended for shared configuration:

```toml
token_env = "GITHUB_TOKEN"
```

An inline `token` is stored as plaintext in `.multi-repo.toml`. If you use one,
keep the file local and restrict its permissions:

```console
chmod 600 .multi-repo.toml
```

Tokens are redacted from debug output and are not written to the state
database. Provider tokens authenticate REST discovery only; Git handles clone
and fetch authentication.

## Command reference

All commands accept `--config PATH`. Run `multi-repo <command> --help` for the
built-in option reference.

| Command | Purpose |
| --- | --- |
| `sync` | Discover repositories, clone, fetch, and safely fast-forward. |
| `list` | Show active repositories; use `--all` to include inactive ones. |
| `prune` | Remove inactive repositories that pass the safety checks above. |
| `grep <PATTERN> [-- <PATH>...]` | Search active, successfully synchronized working trees. |
| `log` | Show commits from the fetched default branches of synchronized repositories. |
| `self update` | Install the latest release; only for copies installed with the installer script. |

For `list`, `grep`, and `log`, `--repo`, `--source`, and `--tag` filters
combine with AND; repeated values within one category combine with OR.

`grep` searches every selected working tree and prefixes each match with its
repository:

```console
$ multi-repo grep 'TODO|FIXME'
acme/api:src/orders.rs:42:8:    // TODO: paginate archived orders
acme/web:src/pages/history.tsx:17:6:  // FIXME: handle time zones
```

- **Files searched:** dotfiles are included, Git and ripgrep ignore files are
  respected, and binary files, symlinks, and `.git` are skipped.
- **Output:** `repository:path:line:column:text` by default; `--json` emits
  JSON Lines.
- **Exit status:** `0` for matches, `1` for no matches, and `2` for errors.

`log` merges commits from all selected repositories into one list, newest
first:

```console
$ multi-repo log --since '1 week ago'
2026-10-12 16:01  acme/web      9edf262  Ana Costa   Dark mode for settings page
2026-10-11 17:17  acme/infra    739d45c  Priya Shah  Alert on queue backlog
2026-10-10 18:37  acme/api      24aaeba  Ana Costa   Return 404 for archived orders
```

- **Commits shown:** each repository's `origin/<default branch>` as of the
  last `sync`. Local commits and feature branches are not included.
- **Dates:** sorting, `--since`, and `--until` all use the committer date.
  Dates are shown in the local time zone and accept any format Git
  understands, such as `2026-09-01` or `"2 weeks ago"`.
- **Filters:** repeated `--author` or `--grep` patterns combine with OR.
- **JSON:** `--json` emits one JSON Lines object per commit, including full
  author and committer details.
- **Exit status:** `0` when commits are shown, `1` when none match, and `2` if
  any repository could not be read.

Like `git log`, `--since` stops following history at the first commit older
than the cutoff, so a newer commit behind it can be missed.

## Workspace data

Repositories are stored under `<root>/repos/`. The transactional inventory,
workspace lock, and temporary clones are stored under `<root>/.multi-repo/`.
Incomplete clones are not moved into `repos/`. Only one mutating operation can
run at a time, but search remains available during synchronization.
