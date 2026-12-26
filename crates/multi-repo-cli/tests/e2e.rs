use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

#[test]
fn toml_errors_do_not_expose_credentials() {
    let temp = TempDir::new().unwrap();
    let config = temp.path().join(".multi-repo.toml");
    let manifest = temp.path().join("repos.toml");
    for contents in [
        "token = \"sensitive-token\" typo\n",
        "token = \"sensitive-token\n",
        "root = [\"sensitive-token\"]\n",
        "\"sensitive-token\" = true\n",
        "[[source]]\nname = \"github\"\nkind = \"sensitive-token\"\n",
        "# Unicode before the error: é\ntoken = \"sensitive-token\" typo\n",
    ] {
        for external_manifest in [false, true] {
            if external_manifest {
                fs::write(
                    &config,
                    "[[source]]\nname = \"catalog\"\nkind = \"manifest\"\npath = \"repos.toml\"\n",
                )
                .unwrap();
                fs::write(&manifest, contents).unwrap();
            } else {
                fs::write(&config, contents).unwrap();
            }
            let output = command(temp.path(), ["sync", "--dry-run"]);
            assert_eq!(output.status.code(), Some(2));
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(stderr.contains("invalid TOML at line"), "{stderr}");
            assert!(stderr.contains("column"), "{stderr}");
            assert!(!stderr.contains("sensitive-token"), "{stderr}");
            assert!(!String::from_utf8_lossy(&output.stdout).contains("sensitive-token"));
        }
    }
}

#[test]
fn self_update_runs_the_installer_only_for_installer_copies() {
    let temp = TempDir::new().unwrap();
    let binary = temp.path().join("bin/multi-repo");
    let receipt = temp.path().join("multi-repo/multi-repo-receipt.json");
    let curl = temp.path().join("curl");
    fs::create_dir(temp.path().join("bin")).unwrap();
    fs::create_dir(temp.path().join("multi-repo")).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_multi-repo"), &binary).unwrap();
    let update = |curl_script: &str| {
        fs::write(&curl, format!("#!/bin/sh\n{curl_script}\n")).unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
        Command::new(&binary)
            .args(["self", "update"])
            .current_dir(temp.path())
            .env("XDG_CONFIG_HOME", temp.path())
            .env("PATH", format!("{}:/usr/bin:/bin", text(temp.path())))
            .output()
            .unwrap()
    };
    let installer = "echo 'echo \"installing to $MULTI_REPO_INSTALL_DIR\"'";

    let output = update(installer);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not installed by the installer"));

    let contents = serde_json::json!({ "install_prefix": temp.path() }).to_string();
    fs::write(receipt, contents).unwrap();
    let output = update(installer);
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("installing to {}\n", text(temp.path()))
    );

    let output = update("echo 'echo partial'; exit 22");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

#[test]
fn fetch_all_branches_supports_new_and_existing_clones() {
    for all_branches_on_clone in [false, true] {
        for default_branch in ["", "default_branch = \"main\"\n"] {
            assert_branch_fetch_behavior(all_branches_on_clone, default_branch);
        }
    }
}

fn assert_branch_fetch_behavior(all_branches_on_clone: bool, default_branch: &str) {
    let temp = TempDir::new().unwrap();
    let remote = temp.path().join("remote.git");
    let seed = temp.path().join("seed");
    git(
        temp.path(),
        ["init", "--bare", "--initial-branch=main", text(&remote)],
    );
    git(temp.path(), ["init", "--initial-branch=main", text(&seed)]);
    git(&seed, ["config", "user.name", "Test"]);
    git(&seed, ["config", "user.email", "test@example.com"]);
    fs::write(seed.join("file.txt"), "main\n").unwrap();
    git(&seed, ["add", "."]);
    git(&seed, ["commit", "-m", "initial"]);
    git(&seed, ["branch", "feature/topic"]);
    git(&seed, ["remote", "add", "origin", text(&remote)]);
    git(&seed, ["push", "origin", "main", "feature/topic"]);

    let config = temp.path().join(".multi-repo.toml");
    let manifest = format!(
        "[[repo]]\nid = \"repo\"\nurl = {:?}\n{default_branch}",
        text(&remote)
    );
    fs::write(temp.path().join("repos.toml"), manifest).unwrap();
    let setting = if all_branches_on_clone {
        "fetch_all_branches = true\n"
    } else {
        ""
    };
    let source = "\n[[source]]\nname = \"catalog\"\nkind = \"manifest\"\npath = \"repos.toml\"\n";
    fs::write(&config, format!("{source}{setting}")).unwrap();
    assert_success(&command(temp.path(), ["sync"]));
    let checkout = temp.path().join("repos/catalog/repo");
    let main_head = git_revision(&seed, "main");
    assert_eq!(git_revision(&checkout, "HEAD"), main_head);
    assert_eq!(
        git_revision(&checkout, "origin/feature/topic").is_some(),
        all_branches_on_clone
    );

    git(&seed, ["checkout", "feature/topic"]);
    fs::write(seed.join("file.txt"), "feature\n").unwrap();
    git(&seed, ["commit", "-am", "feature update"]);
    git(&seed, ["push", "origin", "feature/topic"]);
    let feature_head = git_revision(&seed, "HEAD");
    assert_success(&command(temp.path(), ["sync"]));
    assert_eq!(
        git_revision(&checkout, "origin/feature/topic"),
        if all_branches_on_clone {
            feature_head.clone()
        } else {
            None
        }
    );

    fs::write(&config, format!("{source}fetch_all_branches = true\n")).unwrap();
    assert_success(&command(temp.path(), ["sync"]));
    assert_eq!(
        git_revision(&checkout, "origin/feature/topic"),
        feature_head
    );
    assert_eq!(git_revision(&checkout, "HEAD"), main_head);
    assert_eq!(
        fs::read_to_string(checkout.join("file.txt")).unwrap(),
        "main\n"
    );

    // Git can create the local branch from its name alone and track the remote one.
    git(&checkout, ["checkout", "feature/topic"]);
    assert_eq!(
        git_revision(&checkout, "feature/topic@{upstream}"),
        feature_head
    );

    // Fetching updates remote refs without moving a checked-out feature branch or its files.
    git(
        &checkout,
        ["checkout", "-b", "local-feature", "origin/feature/topic"],
    );
    fs::write(checkout.join("file.txt"), "local changes\n").unwrap();
    git(
        &seed,
        ["commit", "--allow-empty", "-m", "another feature update"],
    );
    git(&seed, ["push", "origin", "feature/topic"]);
    assert_success(&command(temp.path(), ["sync"]));
    assert_eq!(
        git_revision(&checkout, "origin/feature/topic"),
        git_revision(&seed, "HEAD")
    );
    assert_eq!(git_revision(&checkout, "HEAD"), feature_head);
    assert_eq!(
        fs::read_to_string(checkout.join("file.txt")).unwrap(),
        "local changes\n"
    );

    git(&seed, ["push", "origin", "--delete", "feature/topic"]);
    assert_success(&command(temp.path(), ["sync"]));
    assert!(git_revision(&checkout, "origin/feature/topic").is_none());
    assert_eq!(
        git_revision(&checkout, "refs/heads/local-feature"),
        feature_head
    );
}

fn git_revision(path: &Path, reference: &str) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--verify", "--quiet", reference])
        .output()
        .unwrap();
    if output.status.code() == Some(1) {
        return None;
    }
    assert_success(&output);
    Some(String::from_utf8(output.stdout).unwrap().trim().to_owned())
}

#[test]
fn inline_repository_sync_list_and_working_tree_search() {
    let temp = TempDir::new().unwrap();
    let workspace = temp.path().join("workspace");
    let nested = workspace.join("nested/directory");
    fs::create_dir_all(&nested).unwrap();
    let remote = temp.path().join("remote.git");
    let seed = temp.path().join("seed");
    git(
        temp.path(),
        ["init", "--bare", "--initial-branch=main", text(&remote)],
    );
    git(temp.path(), ["init", "--initial-branch=main", text(&seed)]);
    git(&seed, ["config", "user.name", "Test"]);
    git(&seed, ["config", "user.email", "test@example.com"]);
    fs::write(seed.join("README.md"), "needle from remote\n").unwrap();
    fs::write(seed.join(".gitignore"), "ignored/\n").unwrap();
    fs::write(
        seed.join("pyproject.toml"),
        "[project]\nname = \"service\"\n",
    )
    .unwrap();
    fs::create_dir(seed.join("src")).unwrap();
    fs::write(seed.join("src/service.py"), "print('service')\n").unwrap();
    git(&seed, ["add", "."]);
    git(&seed, ["commit", "-m", "initial"]);
    git(&seed, ["remote", "add", "origin", text(&remote)]);
    git(&seed, ["push", "-u", "origin", "main"]);

    let config = workspace.join(".multi-repo.toml");
    fs::write(
        &config,
        format!(
            "[[repo]]\nid = \"acme/repo\"\nurl = {:?}\ndefault_branch = \"main\"\ntags = [\"test\"]\n",
            text(&remote)
        ),
    )
    .unwrap();

    let dry_run = command(&nested, ["sync", "--dry-run"]);
    assert_success(&dry_run);
    let dry_run_stdout = String::from_utf8_lossy(&dry_run.stdout);
    assert!(dry_run_stdout.contains("source workspace: 1 repository"));
    assert!(dry_run_stdout.contains("  + acme/repo"));
    assert!(!workspace.join(".multi-repo").exists());

    let sync = command(&nested, ["sync"]);
    assert_success(&sync);
    assert!(String::from_utf8_lossy(&sync.stdout).contains("acme/repo: cloned"));

    assert_detected_language_changes(&seed, &nested);

    let unchanged = command(&nested, ["sync", "--dry-run"]);
    assert_success(&unchanged);
    let unchanged_stdout = String::from_utf8_lossy(&unchanged.stdout);
    assert!(unchanged_stdout.contains("repository changes: none"));
    assert!(!unchanged_stdout.contains("unchanged"));

    let list = command(&nested, ["list", "--tag", "test", "--source", "workspace"]);
    assert_success(&list);
    assert!(String::from_utf8_lossy(&list.stdout).contains("acme/repo"));

    let checkout = workspace.join("repos/acme/repo");
    fs::write(checkout.join("local.txt"), "needle from untracked\n").unwrap();
    fs::create_dir(checkout.join("ignored")).unwrap();
    fs::write(checkout.join("ignored/no.txt"), "needle ignored\n").unwrap();
    let grep = command(&nested, ["grep", "-F", "needle", "--sort-path"]);
    assert_success(&grep);
    let stdout = String::from_utf8_lossy(&grep.stdout);
    assert!(stdout.contains("acme/repo:README.md:1:1:needle from remote"));
    assert!(stdout.contains("acme/repo:local.txt:1:1:needle from untracked"));
    assert!(!stdout.contains("ignored/no.txt"));

    let colored = command(
        &nested,
        ["grep", "-F", "needle", "--sort-path", "--color", "always"],
    );
    assert_success(&colored);
    let colored_stdout = String::from_utf8_lossy(&colored.stdout);
    assert!(colored_stdout.contains("\x1b[1;31mneedle\x1b[0m from remote"));
    assert!(colored_stdout.contains("\x1b[1;31mneedle\x1b[0m from untracked"));

    let repos = command(&nested, ["grep", "needle", "--repos-with-matches"]);
    assert_success(&repos);
    assert_eq!(String::from_utf8_lossy(&repos.stdout).trim(), "acme/repo");

    let json_output = command(
        &nested,
        ["grep", "-F", "needle", "--json", "--color", "always"],
    );
    assert_success(&json_output);
    let events = String::from_utf8(json_output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|event| event["type"] == "match"));
    assert!(events.iter().all(|event| event["repo"] == "acme/repo"));

    let no_match = command(&nested, ["grep", "absent-literal"]);
    assert_eq!(no_match.status.code(), Some(1));
    assert_eq!(no_match.stdout, b"");

    assert_search_buffering(&nested, &checkout);
    assert_prune_behavior(&workspace, &nested, &config, &checkout);
}

fn assert_search_buffering(directory: &Path, checkout: &Path) {
    // Small results only reach stdout during the final buffer flush.
    #[cfg(unix)]
    for sort in [false, true] {
        let mut args = vec!["grep", "needle"];
        if sort {
            args.push("--sort-path");
        }
        let (reader, writer) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(reader);
        let closed_pipe = Command::new(env!("CARGO_BIN_EXE_multi-repo"))
            .current_dir(directory)
            .args(&args)
            .stdout(std::os::fd::OwnedFd::from(writer))
            .output()
            .unwrap();
        assert_success(&closed_pipe);
        assert_eq!(closed_pipe.stderr, b"");

        #[cfg(target_os = "linux")]
        {
            let failed = Command::new(env!("CARGO_BIN_EXE_multi-repo"))
                .current_dir(directory)
                .args(&args)
                .stdout(
                    fs::OpenOptions::new()
                        .write(true)
                        .open("/dev/full")
                        .unwrap(),
                )
                .output()
                .unwrap();
            assert_eq!(failed.status.code(), Some(2));
            assert!(String::from_utf8_lossy(&failed.stderr).contains("<stdout>"));
        }
    }

    // Cross buffer boundaries and leave a final partial buffer in both output modes.
    fs::write(
        checkout.join("local.txt"),
        "needle from untracked\n".repeat(400),
    )
    .unwrap();
    let mut expected = vec!["acme/repo:README.md:1:1:needle from remote".to_owned()];
    expected.extend(
        (1..=400).map(|line| format!("acme/repo:local.txt:{line}:1:needle from untracked")),
    );
    expected.sort();
    for sort in [false, true] {
        let mut args = vec!["grep", "needle"];
        if sort {
            args.push("--sort-path");
        }
        let output = command(directory, &args);
        assert_success(&output);
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.ends_with('\n'));
        let mut lines = stdout.lines().collect::<Vec<_>>();
        lines.sort_unstable();
        assert_eq!(lines, expected);

        args.push("--json");
        let output = command(directory, &args);
        assert_success(&output);
        let events = String::from_utf8(output.stdout).unwrap();
        assert_eq!(events.lines().count(), 401);
        for line in events.lines() {
            let event: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(event["type"], "match");
        }
    }
    let counts = command(directory, ["grep", "needle", "--count", "--sort-path"]);
    assert_success(&counts);
    assert_eq!(
        counts.stdout,
        b"acme/repo:README.md:1\nacme/repo:local.txt:400\n"
    );
}

fn assert_detected_language_changes(seed: &Path, nested: &Path) {
    let language = command(nested, ["list", "--tag", "language:python"]);
    assert_success(&language);
    assert!(String::from_utf8_lossy(&language.stdout).contains("acme/repo"));
    let other_language = command(nested, ["list", "--tag", "language:go"]);
    assert_success(&other_language);
    assert_eq!(other_language.stdout, b"");

    fs::remove_file(seed.join("pyproject.toml")).unwrap();
    fs::remove_file(seed.join("src/service.py")).unwrap();
    fs::remove_dir(seed.join("src")).unwrap();
    fs::write(seed.join("go.mod"), "module example.com/service\n").unwrap();
    fs::write(seed.join("main.go"), "package main\n").unwrap();
    git(seed, ["add", "-A"]);
    git(seed, ["commit", "-m", "rewrite service in Go"]);
    git(seed, ["push", "origin", "main"]);
    assert_success(&command(nested, ["sync"]));

    let old_language = command(nested, ["list", "--tag", "language:python"]);
    assert_success(&old_language);
    assert_eq!(old_language.stdout, b"");
    let new_language = command(nested, ["list", "--tag", "language:go"]);
    assert_success(&new_language);
    assert!(String::from_utf8_lossy(&new_language.stdout).contains("acme/repo"));
}

fn assert_prune_behavior(workspace: &Path, nested: &Path, config: &Path, checkout: &Path) {
    let orphan = workspace.join("repos/github/IOOPM-UU");
    fs::create_dir_all(&orphan).unwrap();
    assert_success(&command(nested, ["prune"]));
    assert!(!orphan.exists());
    assert!(checkout.exists());

    fs::write(config, "").unwrap();
    let dry_sync = command(nested, ["sync", "--dry-run"]);
    assert_success(&dry_sync);
    assert!(String::from_utf8_lossy(&dry_sync.stdout).contains("  - acme/repo"));
    assert!(String::from_utf8_lossy(&command(nested, ["list"]).stdout).contains("acme/repo"));
    assert_success(&command(nested, ["sync"]));
    assert_eq!(command(nested, ["list"]).stdout, b"");
    let inactive = command(nested, ["list", "--all"]);
    assert_success(&inactive);
    assert!(String::from_utf8_lossy(&inactive.stdout).contains("acme/repo (inactive)"));

    let dirty_prune = command(nested, ["prune"]);
    assert_success(&dirty_prune);
    assert!(
        String::from_utf8_lossy(&dirty_prune.stdout).contains("working tree has local changes")
    );
    assert!(checkout.exists());

    fs::remove_file(checkout.join("local.txt")).unwrap();
    fs::write(checkout.join("README.md"), "local committed work\n").unwrap();
    git(checkout, ["config", "user.name", "Test"]);
    git(checkout, ["config", "user.email", "test@example.com"]);
    git(checkout, ["add", "README.md"]);
    git(checkout, ["commit", "-m", "local work"]);
    let local_state_prune = command(nested, ["prune"]);
    assert_success(&local_state_prune);
    assert!(String::from_utf8_lossy(&local_state_prune.stdout).contains("local commits"));
    assert!(checkout.exists());

    git(checkout, ["reset", "--hard", "origin/main"]);
    git(checkout, ["checkout", "--detach"]);
    fs::write(checkout.join("README.md"), "detached local work\n").unwrap();
    git(checkout, ["commit", "-am", "detached local work"]);
    let detached_head = git_revision(checkout, "HEAD");
    for args in [vec!["prune", "--dry-run"], vec!["prune"]] {
        let output = command(nested, args);
        assert_success(&output);
        assert!(String::from_utf8_lossy(&output.stdout).contains("local commits"));
        assert_eq!(git_revision(checkout, "HEAD"), detached_head);
    }
    git(checkout, ["reset", "--hard", "origin/main"]);

    #[cfg(unix)]
    assert_prune_rejects_symlinks(workspace, nested, checkout);

    let dry_prune = command(nested, ["prune", "--dry-run"]);
    assert_success(&dry_prune);
    assert!(String::from_utf8_lossy(&dry_prune.stdout).contains("acme/repo: would delete"));
    assert!(checkout.exists());

    let prune = command(nested, ["prune"]);
    assert_success(&prune);
    assert!(String::from_utf8_lossy(&prune.stdout).contains("acme/repo: deleted"));
    assert!(!checkout.exists());
    assert!(!workspace.join("repos").exists());
    assert_eq!(command(nested, ["list", "--all"]).stdout, b"");
}

#[cfg(unix)]
fn assert_prune_rejects_symlinks(workspace: &Path, nested: &Path, checkout: &Path) {
    for relative in ["repos/acme", "repos/acme/repo", "repos"] {
        let path = workspace.join(relative);
        let outside = workspace.parent().unwrap().join("outside");
        fs::rename(&path, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        let real_checkout = checkout.canonicalize().unwrap();
        assert!(!real_checkout.starts_with(workspace.canonicalize().unwrap()));
        for args in [vec!["prune", "--dry-run"], vec!["prune"]] {
            let output = command(nested, args);
            assert_eq!(output.status.code(), Some(2));
            assert!(String::from_utf8_lossy(&output.stderr).contains("refusing to prune"));
            assert!(real_checkout.join("README.md").exists());
            let inventory = command(nested, ["list", "--all"]);
            assert_success(&inventory);
            assert!(String::from_utf8_lossy(&inventory.stdout).contains("acme/repo (inactive)"));
        }
        fs::remove_file(&path).unwrap();
        fs::rename(&outside, &path).unwrap();
    }
}

#[test]
fn log_merges_default_branch_commits_by_committer_date() {
    let temp = TempDir::new().unwrap();
    let workspace = temp.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    // A rebased commit is authored before, but committed after, --since.
    let alpha = remote_with_commits(
        temp.path(),
        "alpha",
        &[
            (
                "2026-01-01T12:00:00Z",
                "2026-01-01T12:00:00Z",
                "alpha initial",
            ),
            (
                "2026-03-01T12:00:00Z",
                "2026-03-01T12:00:00Z",
                "alpha feature",
            ),
            (
                "2025-12-01T12:00:00Z",
                "2026-05-01T12:00:00Z",
                "alpha rebased",
            ),
        ],
    );
    let beta = remote_with_commits(
        temp.path(),
        "beta",
        &[
            (
                "2026-02-01T12:00:00Z",
                "2026-02-01T12:00:00Z",
                "beta initial",
            ),
            ("2026-04-01T12:00:00Z", "2026-04-01T12:00:00Z", "beta fix"),
        ],
    );
    fs::write(
        workspace.join(".multi-repo.toml"),
        format!(
            "[[repo]]\nid = \"acme/alpha\"\nurl = {:?}\n\n[[repo]]\nid = \"acme/beta\"\nurl = {:?}\n",
            text(&alpha),
            text(&beta)
        ),
    )
    .unwrap();
    assert_success(&command(&workspace, ["sync"]));

    // Commits that only exist locally are not part of the fetched default branch.
    let checkout = workspace.join("repos/acme/alpha");
    git(&checkout, ["config", "user.name", "Test"]);
    git(&checkout, ["config", "user.email", "test@example.com"]);
    git(&checkout, ["commit", "--allow-empty", "-m", "alpha local"]);

    let output = log_command(&workspace, ["log", "--since", "2026-02-15"]);
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<_> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{stdout}");
    for (line, (date, repo, subject)) in lines.iter().zip([
        ("2026-05-01 12:00", "acme/alpha", "alpha rebased"),
        ("2026-04-01 12:00", "acme/beta ", "beta fix"),
        ("2026-03-01 12:00", "acme/alpha", "alpha feature"),
    ]) {
        assert!(line.starts_with(&format!("{date}  {repo}  ")), "{line}");
        assert!(line.ends_with(&format!("Test  {subject}")), "{line}");
    }

    let output = log_command(
        &workspace,
        [
            "log",
            "--since",
            "2026-02-15",
            "--until",
            "2026-04-15",
            "--repo",
            "*/beta",
            "--json",
        ],
    );
    assert_success(&output);
    let commits = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0]["repo"], "acme/beta");
    assert_eq!(commits[0]["subject"], "beta fix");
    assert_eq!(commits[0]["committer"]["date"], "2026-04-01T12:00:00Z");
    assert_eq!(
        commits[0]["hash"].as_str(),
        git_revision(&beta, "main").as_deref()
    );

    let none = log_command(&workspace, ["log", "--since", "2030-01-01"]);
    assert_eq!(none.status.code(), Some(1));
    assert_eq!(none.stdout, b"");
}

/// Creates a bare remote whose `main` holds empty commits with the given
/// author dates, committer dates, and subjects.
fn remote_with_commits(parent: &Path, name: &str, commits: &[(&str, &str, &str)]) -> PathBuf {
    let remote = parent.join(format!("{name}.git"));
    let seed = parent.join(name);
    git(
        parent,
        ["init", "--bare", "--initial-branch=main", text(&remote)],
    );
    git(parent, ["init", "--initial-branch=main", text(&seed)]);
    git(&seed, ["config", "user.name", "Test"]);
    git(&seed, ["config", "user.email", "test@example.com"]);
    for (author_date, commit_date, subject) in commits {
        let output = Command::new("git")
            .arg("-C")
            .arg(&seed)
            .args(["commit", "--allow-empty", "-m", subject])
            .env("GIT_AUTHOR_DATE", author_date)
            .env("GIT_COMMITTER_DATE", commit_date)
            .output()
            .unwrap();
        assert_success(&output);
    }
    git(&seed, ["remote", "add", "origin", text(&remote)]);
    git(&seed, ["push", "origin", "main"]);
    remote
}

fn log_command<I, S>(directory: &Path, args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    // Local commit dates are rendered in a fixed time zone.
    Command::new(env!("CARGO_BIN_EXE_multi-repo"))
        .current_dir(directory)
        .env("TZ", "UTC")
        .args(args)
        .output()
        .unwrap()
}

fn command<I, S>(directory: &Path, args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    Command::new(env!("CARGO_BIN_EXE_multi-repo"))
        .current_dir(directory)
        .args(args)
        .output()
        .unwrap()
}

fn git<I, S>(path: &Path, args: I)
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert_success(&output);
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "command failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}
