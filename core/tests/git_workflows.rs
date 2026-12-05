use gitrin_core::{
    git::{decode, Git},
    model::{Action, BranchTrackingEdit, MergeMode, ConflictFileAction, ConflictSide, DiffSource, Draft, HistoryTarget, OperationOutcome, Search, Selection},
    Repository,
};
use std::{fs, path::Path, sync::atomic::AtomicBool};
use tempfile::TempDir;

struct Fixture {
    temp: TempDir,
    repo: Repository,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("repo");
        fs::create_dir(&path).unwrap();
        let git = Git::new(&path);
        git.write(&["init", "-b", "main"]).unwrap();
        git.write(&["config", "user.name", "Test Author"]).unwrap();
        git.write(&["config", "user.email", "test@example.invalid"])
            .unwrap();
        git.write(&["config", "commit.gpgsign", "false"]).unwrap();
        Self {
            repo: Repository::open(&path).unwrap(),
            temp,
        }
    }

    fn file(&self, path: &str, text: &str) {
        fs::write(self.repo.root.join(path), text).unwrap();
    }

    fn commit(&self, title: &str) -> String {
        self.repo.git.write(&["add", "-A"]).unwrap();
        act(
            &self.repo,
            Action::Commit {
                title: title.into(),
                body: "説明\n\nsecond paragraph".into(),
                amend: false,
                include: vec![],
                planned_lines: vec![],
                expected: None,
            },
        )
        .unwrap();
        self.repo.head().unwrap()
    }

    fn link(&self, branch: &str) -> Repository {
        let path = self.temp.path().join(branch);
        act(
            &self.repo,
            Action::AddWorktree {
                path: path.to_string_lossy().into(),
                branch: branch.into(),
                create: true,
                source: None,
                open_in_new_window: None,
            },
        )
        .unwrap();
        Repository::open(&path).unwrap()
    }
}

fn act(
    repo: &Repository,
    action: Action,
) -> gitrin_core::git::Result<gitrin_core::model::ActionResult> {
    repo.run_operation(action, None, &AtomicBool::new(false))
}

fn act_with_plan(
    repo: &Repository,
    action: Action,
) -> gitrin_core::git::Result<gitrin_core::model::ActionResult> {
    repo.run_operation(action, Some(auto_plan(repo)), &AtomicBool::new(false))
}

#[test]
fn edits_branch_name_and_tracking_in_a_linked_worktree() {
    let f = Fixture::new();
    f.file("file", "base\n");
    let head = f.commit("Base");
    let linked = f.link("topic");
    f.repo.git.write(&["remote", "add", "origin", "."]).unwrap();
    let remote = "refs/remotes/origin/releases/next";
    f.repo.git.write(&["update-ref", remote, &head]).unwrap();
    f.repo.git.write(&["branch", "--set-upstream-to", "refs/heads/main", "topic"]).unwrap();
    linked.git.write(&["config", "branch.topic.description", "Description"]).unwrap();
    fs::write(linked.root.join("file"), "uncommitted\n").unwrap();

    act(&f.repo, Action::EditBranch {
        branch: "refs/heads/topic".into(),
        name: "release/next".into(),
        tracking: Some(BranchTrackingEdit {
            expected: Some("refs/heads/main".into()),
            upstream: Some(remote.into()),
        }),
    }).unwrap();
    let reference = "refs/heads/release/next";
    assert!(f.repo.find_branch("refs/heads/topic").is_err());
    assert_eq!(linked.branch().as_deref(), Some(reference));
    let edited = f.repo.find_branch(reference).unwrap();
    assert_eq!(edited.oid, head);
    assert_eq!(edited.upstream.as_deref(), Some(remote));
    assert_eq!(edited.upstream_remote.as_deref(), Some("origin"));
    assert_eq!(edited.upstream_ref.as_deref(), Some("refs/heads/releases/next"));
    assert_eq!(linked.git.text(&["config", "branch.release/next.description"]).unwrap(), "Description");
    assert_eq!(fs::read_to_string(linked.root.join("file")).unwrap(), "uncommitted\n");

    f.repo.git.write(&["update-ref", "-d", remote]).unwrap();
    act(&linked, Action::EditBranch {
        branch: reference.into(),
        name: "renamed".into(),
        tracking: None,
    }).unwrap();
    let reference = "refs/heads/renamed";
    assert_eq!(linked.branch().as_deref(), Some(reference));
    assert_eq!(linked.find_branch(reference).unwrap().upstream.as_deref(), Some(remote));

    act(&linked, Action::EditBranch {
        branch: reference.into(),
        name: "renamed".into(),
        tracking: Some(BranchTrackingEdit { expected: Some(remote.into()), upstream: None }),
    }).unwrap();
    assert_eq!(linked.find_branch(reference).unwrap().upstream, None);
}

#[test]
fn branch_edit_errors_preserve_the_branch_name_and_upstream() {
    let f = Fixture::new();
    f.file("file", "base\n");
    let head = f.commit("Base");
    f.repo.git.write(&["branch", "--track", "topic", "main"]).unwrap();
    let unconfigured = "refs/remotes/unconfigured/topic";
    f.repo.git.write(&["update-ref", unconfigured, &head]).unwrap();
    let reference = "refs/heads/topic";
    let upstream = "refs/heads/main";

    for (name, expected, target) in [
        ("main", Some(upstream), None),
        ("renamed", Some(upstream), Some("refs/remotes/origin/missing")),
        ("renamed", Some(upstream), Some(unconfigured)),
        ("renamed", Some(upstream), Some(reference)),
        ("renamed", None, None),
    ] {
        let result = act(&f.repo, Action::EditBranch {
            branch: reference.into(),
            name: name.into(),
            tracking: Some(BranchTrackingEdit { expected: expected.map(str::to_owned), upstream: target.map(str::to_owned) }),
        });
        assert!(result.is_err(), "accepted {name:?} and {target:?}");
        assert!(f.repo.find_branch("refs/heads/renamed").is_err());
        let branch = f.repo.find_branch(reference).unwrap();
        assert_eq!(branch.oid, head);
        assert_eq!(branch.upstream.as_deref(), Some(upstream));
    }
}

#[test]
fn generated_message_uses_committed_patch_and_changes_only_history_messages() {
    let f = Fixture::new();
    f.file("source", "base\n");
    f.file(".gitattributes", "*.dat -diff\n*.bin diff\n");
    f.commit("Use English titles");
    f.file("source", "base\nstaged-change\n");
    f.file("opaque.dat", "printable but marked binary");
    fs::create_dir(f.repo.root.join("media")).unwrap();
    fs::write(f.repo.root.join("media/raw.bin"), b"\0binary payload").unwrap();
    f.repo.git.write(&["add", "--", "source", "opaque.dat", "media"]).unwrap();
    f.file("source", "base\nstaged-change\nworktree-secret\n");
    let target = act(&f.repo, Action::Commit {
        title: "  ".into(), body: "User context".into(), amend: false, include: vec![],
        planned_lines: vec![], expected: None,
    }).unwrap().pending_message.unwrap();
    assert_eq!(f.repo.commit(&target.head).unwrap().title, "変更を保存");
    let input = f.repo.commit_message_input(&target.head, &AtomicBool::new(false)).unwrap();
    let input = serde_json::to_value(input).unwrap();
    assert_eq!(input["filenames"], serde_json::json!(["raw.bin", "opaque.dat"]));
    let text = input.to_string();
    assert!(text.contains("+staged-change"));
    assert!(text.contains("Use English titles"));
    for excluded in ["private/", "media/", "binary payload", "marked binary", "worktree-secret", "User context"] {
        assert!(!text.contains(excluded), "input contained {excluded}");
    }

    f.file("later", "second commit\n");
    f.repo.git.write(&["add", "--", "later"]).unwrap();
    let next = act(&f.repo, Action::Commit {
        title: "".into(), body: "".into(), amend: false, include: vec![],
        planned_lines: vec![], expected: None,
    }).unwrap().pending_message.unwrap();
    f.file("later", "staged after commit\n");
    f.repo.git.write(&["add", "--", "later"]).unwrap();
    let index = f.repo.git.read(&["diff", "--cached"]).unwrap();
    let working = f.repo.git.read(&["diff"]).unwrap();
    let rewrite = f.repo.apply_generated_message(&target.branch, &target.head, Draft {
        title: "Update source and assets".into(), body: "Generated body".into(),
    }).unwrap();
    let edited = f.repo.commit(&rewrite[&target.head]).unwrap();
    assert_eq!(edited.title, "Update source and assets");
    assert_eq!(edited.body.trim_end(), "User context");
    let new_tip = &rewrite[&next.head];
    assert_eq!(f.repo.head().as_ref(), Some(new_tip));
    assert_eq!(f.repo.commit(new_tip).unwrap().parents, [edited.oid]);
    assert_eq!(index, f.repo.git.read(&["diff", "--cached"]).unwrap());
    assert_eq!(working, f.repo.git.read(&["diff"]).unwrap());
    f.repo.git.write(&["update-ref", "refs/remotes/origin/main", new_tip]).unwrap();
    assert!(f.repo.apply_generated_message(&next.branch, new_tip, Draft {
        title: "Must leave the published commit intact".into(), body: "".into(),
    }).is_err());
}

#[test]
fn generated_message_updates_new_branch_without_switching_from_initial_worktree() {
    let f = Fixture::new();
    f.file("initial", "selected\n");
    f.file("remaining", "leave here\n");
    let result = act(&f.repo, Action::CommitNewBranch {
        name: "feature".into(), head: None, branch: f.repo.branch(),
        version: f.repo.snapshot().unwrap().change_version,
        title: "".into(), body: "".into(), include: vec!["initial".into()], planned_lines: vec![],
    }).unwrap();
    let target = result.pending_message.unwrap();
    let input = f.repo.commit_message_input(&target.head, &AtomicBool::new(false)).unwrap();
    assert!(!serde_json::to_string(&input).unwrap().contains("leave here"));
    let rewrite = f.repo.apply_generated_message(&target.branch, &target.head, Draft {
        title: "Add initial file".into(), body: "".into(),
    }).unwrap();
    assert_eq!(f.repo.commit(&rewrite[&target.head]).unwrap().title, "Add initial file");
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/main"));
    assert_eq!(f.repo.head(), None);
    assert_eq!(fs::read_to_string(f.repo.root.join("remaining")).unwrap(), "leave here\n");
}

#[test]
fn change_icons_compare_with_head_regardless_of_staging() {
    let f = Fixture::new();
    f.file("tracked.txt", "original\n");
    assert_eq!(f.repo.snapshot().unwrap().head_changes["tracked.txt"], 'A');
    f.commit("initial");

    f.file("new.txt", "some lines\n");
    assert_eq!(f.repo.snapshot().unwrap().head_changes["new.txt"], 'A');
    f.repo.git.write(&["add", "new.txt"]).unwrap();
    f.file("new.txt", "some lines\nadditional line\n");
    let snapshot = f.repo.snapshot().unwrap();
    assert_eq!(snapshot.head_changes["new.txt"], 'A');
    assert!(snapshot.changes.iter().any(|file| file.path == "new.txt"
        && file.staged == 'A' && file.unstaged == 'M'));

    f.file("tracked.txt", "changed\n");
    f.repo.git.write(&["add", "tracked.txt"]).unwrap();
    assert_eq!(f.repo.snapshot().unwrap().head_changes["tracked.txt"], 'M');
    f.file("tracked.txt", "original\n");
    let snapshot = f.repo.snapshot().unwrap();
    assert!(snapshot.changes.iter().any(|file| file.path == "tracked.txt"));
    assert!(!snapshot.head_changes.contains_key("tracked.txt"));

    f.repo.git.write(&["rm", "--cached", "-f", "tracked.txt"]).unwrap();
    assert!(!f.repo.snapshot().unwrap().head_changes.contains_key("tracked.txt"));
    f.file("tracked.txt", "replacement\n");
    assert_eq!(f.repo.snapshot().unwrap().head_changes["tracked.txt"], 'M');
    fs::remove_file(f.repo.root.join("tracked.txt")).unwrap();
    assert_eq!(f.repo.snapshot().unwrap().head_changes["tracked.txt"], 'D');
}

#[test]
fn head_change_detects_a_rename_before_staging_without_writing_the_index() {
    let f = Fixture::new();
    f.file("original.txt", "original content\n");
    f.commit("initial");
    fs::rename(f.repo.root.join("original.txt"), f.repo.root.join("renamed file.txt")).unwrap();

    let index = f.repo.git_dir.join("index");
    let before = fs::read(&index).unwrap();
    let unstaged = f.repo.snapshot().unwrap().head_changes;
    assert_eq!(unstaged["renamed file.txt"], 'R');
    assert_eq!(unstaged["original.txt"], 'R');
    assert_eq!(fs::read(&index).unwrap(), before);

    f.repo.git.write(&["add", "-A"]).unwrap();
    assert_eq!(f.repo.snapshot().unwrap().head_changes, unstaged);
}

#[test]
fn reset_tracking_reapplies_ignores_and_rebuilds_only_the_index() {
    let f = Fixture::new();
    f.file("ignored.txt", "keep me\n");
    f.file("tracked.txt", "before\n");
    let head = f.commit("initial");
    f.file(".gitignore", "ignored.txt\n");
    f.file("tracked.txt", "staged version\n");
    f.repo.git.write(&["add", "--", "tracked.txt"]).unwrap();
    f.file("tracked.txt", "worktree version\n");
    f.file("new file.txt", "new\n");

    let action = Action::ResetTracking {
        root: f.repo.root.to_str().unwrap().into(),
        directory: None,
    };
    let lock = f.repo.git_dir.join("index.lock");
    fs::write(&lock, "owned by another process").unwrap();
    assert!(act(&f.repo, action.clone()).is_err());
    assert_eq!(fs::read_to_string(&lock).unwrap(), "owned by another process");
    assert_eq!(f.repo.git.text(&["show", ":tracked.txt"]).unwrap(), "staged version");
    fs::remove_file(&lock).unwrap();

    // Git cannot stage an embedded repository whose HEAD has no commit.
    f.repo.git.write(&["init", "empty repo"]).unwrap();
    assert!(act(&f.repo, action.clone()).is_err());
    assert!(!lock.exists());
    assert_eq!(
        f.repo.git.text(&["show", ":tracked.txt"]).unwrap(),
        "staged version"
    );
    fs::remove_dir_all(f.repo.root.join("empty repo")).unwrap();

    act(&f.repo, action).unwrap();
    assert_eq!(f.repo.head().as_deref(), Some(head.as_str()));
    assert_eq!(
        f.repo.git.text(&["ls-files"]).unwrap(),
        ".gitignore\nnew file.txt\ntracked.txt"
    );
    assert_eq!(f.repo.git.text(&["show", ":tracked.txt"]).unwrap(), "worktree version");
    assert_eq!(fs::read_to_string(f.repo.root.join("ignored.txt")).unwrap(), "keep me\n");
    assert!(f.repo.git.text(&["diff", "--name-only"]).unwrap().is_empty());
}

#[test]
fn history_range_compares_before_the_oldest_commit_through_the_newest() {
    let f = Fixture::new();
    f.file("original", "original\n");
    let root = f.commit("root");
    f.file("temporary", "created\n");
    f.file("kept", "first version\n");
    let oldest = f.commit("oldest");
    fs::remove_file(f.repo.root.join("temporary")).unwrap();
    f.file("kept", "final version\n");
    let newest = f.commit("newest");

    let source = DiffSource::HistoryRange {
        oldest,
        newest: newest.clone(),
    };
    let files = f.repo.files(&source).unwrap();
    assert_eq!(files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["kept"]);
    assert!(f.repo.diff(&source, "kept", None).unwrap().contains("+final version"));
    assert_eq!(
        f.repo.files(&DiffSource::HistoryRange { oldest: root, newest }).unwrap()
            .iter().map(|file| file.path.as_str()).collect::<Vec<_>>(),
        ["kept", "original"]
    );
}

#[test]
fn full_diff_context_reads_the_index_and_the_selected_commit_blob() {
    let f = Fixture::new();
    f.file("old name.txt", "original\nno final newline");
    f.commit("original text");
    f.repo.git.write(&["mv", "old name.txt", "new name.txt"]).unwrap();
    f.file("new name.txt", "worktree text\n");
    assert_eq!(
        f.repo.diff_context(None, "new name.txt", false).unwrap().as_deref(),
        Some("original\nno final newline")
    );
    f.repo.git.write(&["commit", "-qm", "rename only"]).unwrap();
    let new = DiffSource::Commit { oid: f.repo.head().unwrap(), parent: 0 };
    assert_eq!(
        f.repo.diff_context(Some(&new), "new name.txt", false).unwrap().as_deref(),
        Some("original\nno final newline")
    );
    assert_eq!(f.repo.diff_context(None, "untracked.txt", true).unwrap().as_deref(), Some(""));
    assert!(f.repo.diff_context(None, "../outside", true).is_err());
}

#[test]
fn graph_reads_topology_for_the_given_tips_and_titles_only_for_requested_nodes() {
    let f = Fixture::new();
    f.file("file.txt", "one\n");
    let first = f.commit("first");
    f.file("file.txt", "two\n");
    let second = f.commit("second");
    let topology = f.repo.graph_topology(std::slice::from_ref(&second)).unwrap();
    assert_eq!(String::from_utf8(topology).unwrap(), format!("{second} {first}\n{first}\n"));
    let labels = f.repo.graph_labels(&[first.clone(), second.clone()]).unwrap();
    assert_eq!(labels[0].oid, first);
    assert_eq!(labels[0].title, "first");
    assert_eq!(labels[1].oid, second);
    assert_eq!(labels[1].title, "second");
}

#[test]
fn graph_uses_the_cloned_remote_default_even_when_master_and_a_checkout_exist() {
    let f = Fixture::new();
    f.file("file.txt", "one\n");
    f.commit("first");
    f.repo.git.write(&["branch", "master"]).unwrap();
    f.repo.git.write(&["branch", "-m", "release/stable"]).unwrap();
    f.file("file.txt", "two\n");
    let default = f.commit("release");

    let clone = f.temp.path().join("clone");
    Git::new(f.temp.path())
        .write(&["clone", f.repo.root.to_str().unwrap(), clone.to_str().unwrap()])
        .unwrap();
    let repo = Repository::open(&clone).unwrap();
    repo.git.write(&["checkout", "-b", "feature", "origin/master"]).unwrap();
    let snapshot = repo.snapshot().unwrap();
    assert_ne!(snapshot.head.as_deref(), Some(default.as_str()));
    let tips = snapshot.default_branch_tips.unwrap();
    assert_eq!(tips.local_reference, "refs/heads/release/stable");
    assert_eq!(tips.remote_reference.as_deref(), Some("refs/remotes/origin/release/stable"));
    assert_eq!(tips.local.as_deref(), Some(default.as_str()));
    assert_eq!(tips.remote.as_deref(), Some(default.as_str()));
    assert!(snapshot.branches.iter().all(|branch| branch.name != "origin/HEAD"));

    repo.git.write(&["branch", "-D", "release/stable"]).unwrap();
    repo.git.write(&["remote", "rename", "origin", "canonical"]).unwrap();
    let tips = repo.snapshot().unwrap().default_branch_tips.unwrap();
    assert_eq!(tips.local_reference, "refs/heads/release/stable");
    assert_eq!(tips.remote_reference.as_deref(), Some("refs/remotes/canonical/release/stable"));
    assert_eq!(tips.local, None);
    assert_eq!(tips.remote.as_deref(), Some(default.as_str()));
}

#[test]
fn graph_uses_the_configured_local_default_or_the_main_convention() {
    let f = Fixture::new();
    f.file("file.txt", "one\n");
    let main = f.commit("first");
    f.repo.git.write(&["checkout", "-b", "trunk"]).unwrap();
    f.file("file.txt", "two\n");
    let trunk = f.commit("trunk");
    f.repo.git.write(&["checkout", "-b", "master", "main"]).unwrap();
    f.repo.git.write(&["config", "init.defaultBranch", "trunk"]).unwrap();
    let tips = f.repo.snapshot().unwrap().default_branch_tips.unwrap();
    assert_eq!(tips.local.as_deref(), Some(trunk.as_str()));
    assert_eq!(tips.remote, None);

    f.repo.git.write(&["config", "init.defaultBranch", "unused"]).unwrap();
    let tips = f.repo.snapshot().unwrap().default_branch_tips.unwrap();
    assert_eq!(tips.local.as_deref(), Some(main.as_str()));
    assert_eq!(tips.remote, None);
}

#[test]
fn graph_prefers_a_remote_tracking_default_when_remote_head_is_missing() {
    let f = Fixture::new();
    f.file("file.txt", "one\n");
    let main = f.commit("first");
    f.repo.git.write(&["config", "init.defaultBranch", "main"]).unwrap();
    f.repo.git.write(&["remote", "add", "origin", "."]).unwrap();
    f.repo.git.write(&["update-ref", "refs/remotes/origin/master", &main]).unwrap();

    let tips = f.repo.snapshot().unwrap().default_branch_tips.unwrap();
    assert_eq!(tips.remote_reference.as_deref(), Some("refs/remotes/origin/master"));
    assert_eq!(tips.remote.as_deref(), Some(main.as_str()));
    assert_eq!(tips.local, None);
}

#[test]
fn moving_head_back_keeps_branch_history_and_hides_reflog_only_commits() {
    let f = Fixture::new();
    f.file("file.txt", "original\n");
    let original = f.commit("original");
    f.repo.git.write(&["switch", "-c", "elsewhere"]).unwrap();
    f.file("file.txt", "elsewhere\n");
    let elsewhere = f.commit("unrelated branch");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("file.txt", "newest\n");
    let newest = f.commit("later on main");
    let move_to = |oid: &str| act_with_plan(&f.repo, Action::Move {
        selection: Selection::Commit { oid: oid.to_owned() }, create_tracking: false,
    }).unwrap();

    move_to(&original);
    let page = f.repo.history(Some(&original), 0, 1, None).unwrap();
    assert_eq!(page.commits[0].oid, original);
    assert_eq!(page.next, None);
    f.file("file.txt", "detached changes\n");
    let detached = f.commit("later detached");
    let graph = String::from_utf8(f.repo.graph_topology(std::slice::from_ref(&detached)).unwrap()).unwrap();
    assert!(graph.lines().any(|line| line.starts_with(&detached)));
    move_to(&original);

    let reopened = Repository::open(&f.repo.root).unwrap();
    let page = reopened.history(Some(&original), 0, 10, None).unwrap();
    assert_eq!(page.commits.len(), 1);
    assert_eq!(page.commits[0].oid, original);
    let search = Search::Text { query: "later detached".into() };
    let page = reopened.history(Some(&original), 0, 10, Some(&search)).unwrap();
    assert!(page.commits.is_empty());
    let roots = [original.clone(), newest.clone(), elsewhere];
    let graph = String::from_utf8(reopened.graph_topology(&roots).unwrap()).unwrap();
    assert!(!graph.contains(&detached));
    assert!(graph.lines().any(|line| line.starts_with(&format!("{newest} "))));
    reopened.git.write(&["update-ref", "refs/remotes/origin/main", &original]).unwrap();
    assert!(reopened.unpushed_commits(&original).unwrap().is_empty());
    assert_eq!(reopened.unpushed_count(&original).unwrap(), 0);
    assert_eq!(reopened.head().as_deref(), Some(original.as_str()));
    assert_eq!(reopened.git.text(&["rev-parse", "main"]).unwrap(), newest);
}

fn partial(repo: &Repository, path: &str, staged: bool, wanted: &[&str]) {
    let patch = repo
        .diff(&DiffSource::Working { staged }, path, None)
        .unwrap();
    let lines = patch
        .lines()
        .enumerate()
        .filter(|(_, line)| wanted.contains(line))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), wanted.len(), "{patch}");
    act(
        repo,
        Action::Stage {
            path: path.into(),
            staged,
            patch: Some(patch),
            lines,
        },
    )
    .unwrap();
}

fn put(path: &Path, file: &str, text: &str) {
    fs::write(path.join(file), text).unwrap();
}

#[test]
fn discard_restores_only_the_confirmed_paths() {
    let f = Fixture::new();
    f.file("tracked [1]", "original\n");
    f.file("other", "original\n");
    let head = f.commit("initial");
    f.file("tracked [1]", "staged\n");
    f.repo.git.write(&["add", "--", "tracked [1]"]).unwrap();
    f.file("tracked [1]", "working\n");
    f.file("other", "keep me\n");
    let file = f
        .repo
        .status()
        .unwrap()
        .into_iter()
        .find(|file| file.path == "tracked [1]")
        .unwrap();
    let error = act(
        &f.repo,
        Action::Discard {
            file: file.clone(),
            head: None,
        },
    )
    .unwrap_err();
    assert!(error.contains("更新されました"));
    assert_eq!(
        fs::read_to_string(f.repo.root.join("tracked [1]")).unwrap(),
        "working\n"
    );

    act(
        &f.repo,
        Action::Discard {
            file,
            head: Some(head),
        },
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(f.repo.root.join("tracked [1]")).unwrap(),
        "original\n"
    );
    assert_eq!(f.repo.git.text(&["status", "--short"]).unwrap(), " M other");
}

#[test]
fn discard_all_revalidates_the_list_and_restores_staged_and_unstaged_files() {
    let f = Fixture::new();
    f.file("staged [1]", "original\n");
    f.file("deleted", "original\n");
    f.commit("initial");

    f.file("staged [1]", "staged\n");
    f.repo.git.write(&["add", "--", "staged [1]"]).unwrap();
    let action = discard_all_action(&f.repo);
    fs::remove_file(f.repo.root.join("deleted")).unwrap();

    assert_eq!(act(&f.repo, action).unwrap().outcome, OperationOutcome::DiscardChanged);
    assert_eq!(
        f.repo.git.text(&["status", "--short"]).unwrap(),
        " D deleted\nM  \"staged [1]\""
    );

    act(&f.repo, discard_all_action(&f.repo)).unwrap();
    assert!(f.repo.status().unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(f.repo.root.join("deleted")).unwrap(),
        "original\n"
    );
    assert_eq!(
        fs::read_to_string(f.repo.root.join("staged [1]")).unwrap(),
        "original\n"
    );
}

fn discard_all_action(repo: &Repository) -> Action {
    discard_action(repo, None)
}

fn discard_file_action(repo: &Repository, path: &str) -> Action {
    let Action::DiscardAll { head, branch, expected_changes, .. } = discard_all_action(repo) else { unreachable!() };
    Action::DiscardAll { head, branch, expected_changes, directory: None, path: Some(path.into()) }
}

fn discard_action(repo: &Repository, directory: Option<&str>) -> Action {
    Action::DiscardAll {
        head: repo.head(),
        branch: repo.branch(),
        expected_changes: repo.versioned_changes().unwrap().1,
        directory: directory.map(str::to_owned),
        path: None,
    }
}

#[test]
fn discard_file_restores_both_layers_and_leaves_other_changes() {
    let f = Fixture::new();
    f.file("target", "committed\n");
    f.file("other", "committed\n");
    f.commit("base");
    f.file("target", "staged\n");
    f.repo.git.write(&["add", "--", "target"]).unwrap();
    f.file("target", "working\n");
    f.file("other", "keep\n");

    act(&f.repo, discard_file_action(&f.repo, "target")).unwrap();
    assert_eq!(fs::read_to_string(f.repo.root.join("target")).unwrap(), "committed\n");
    let remaining = f.repo.status().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].path, "other");
    assert_eq!(fs::read_to_string(f.repo.root.join("other")).unwrap(), "keep\n");
}

#[test]
fn discard_all_requires_confirmation_again_for_edits_to_the_same_path() {
    let f = Fixture::new();
    f.file("tracked", "original\n");
    f.commit("initial");
    f.file("tracked", "first edit\n");
    let confirmed = discard_all_action(&f.repo);
    f.file("tracked", "a second edit\n");
    assert_eq!(act(&f.repo, confirmed).unwrap().outcome, OperationOutcome::DiscardChanged);
    assert_eq!(fs::read_to_string(f.repo.root.join("tracked")).unwrap(), "a second edit\n");
}

#[test]
fn directory_discard_restores_a_move_into_the_folder_and_preserves_sibling_edits() {
    let f = Fixture::new();
    fs::create_dir_all(f.repo.root.join("src/nested")).unwrap();
    fs::create_dir(f.repo.root.join("src-other")).unwrap();
    f.file("src/nested/file", "inside original\n");
    f.file("src-other/file", "outside original\n");
    f.file("source", "cross-directory rename\n");
    let head = f.commit("initial");
    f.repo.git.write(&["mv", "source", "src/renamed"]).unwrap();
    f.file("src/nested/file", "inside edit\n");
    f.file("src-other/file", "outside staged\n");
    f.repo.git.write(&["add", "src-other/file"]).unwrap();
    f.file("src-other/file", "outside worktree\n");
    let stage = |staged| act(&f.repo, Action::StageFiles {
        paths: ["src/nested/file", "src-other/file", "src/renamed"].map(String::from).into(),
        staged,
        directory: Some("src/".into()),
    }).unwrap();

    stage(false);
    assert_eq!(f.repo.git.text(&["show", ":src/nested/file"]).unwrap(), "inside edit");
    stage(true);
    assert_eq!(f.repo.git.text(&["show", ":src/nested/file"]).unwrap(), "inside original");
    stage(false);
    f.file("src/nested/file", "unstaged edit\n");
    act(&f.repo, Action::DiscardUnstaged {
        files: f.repo.status().unwrap(), head: Some(head), all: true, directory: Some("src/".into()),
    }).unwrap();
    assert_eq!(fs::read_to_string(f.repo.root.join("src/nested/file")).unwrap(), "inside edit\n");

    assert_eq!(act(&f.repo, discard_action(&f.repo, Some("src/"))).unwrap().outcome, OperationOutcome::Completed);
    assert_eq!(fs::read_to_string(f.repo.root.join("src/nested/file")).unwrap(), "inside original\n");
    assert_eq!(f.repo.git.text(&["show", ":src-other/file"]).unwrap(), "outside staged");
    assert_eq!(fs::read_to_string(f.repo.root.join("src-other/file")).unwrap(), "outside worktree\n");
    assert!(!f.repo.root.join("src/renamed").exists());
    assert_eq!(fs::read_to_string(f.repo.root.join("source")).unwrap(), "cross-directory rename\n");
    assert_eq!(f.repo.git.text(&["show", ":source"]).unwrap(), "cross-directory rename");
}

#[test]
fn directory_tracking_reset_applies_ignore_rules_without_changing_the_outside_index() {
    let f = Fixture::new();
    for directory in ["src [1]/nested", "src [1]-other", "deleted"] {
        fs::create_dir_all(f.repo.root.join(directory)).unwrap();
    }
    f.file("src [1]/nested/ignored", "inside original\n");
    f.file("src [1]-other/ignored", "outside original\n");
    f.file("deleted/file", "deleted original\n");
    f.commit("initial");
    f.file(".gitignore", "ignored\n");
    f.file("src [1]/nested/new", "inside new\n");
    f.file("src [1]-other/ignored", "outside staged\n");
    f.repo.git.write(&["add", "src [1]-other/ignored"]).unwrap();
    f.file("src [1]-other/ignored", "outside worktree\n");
    fs::remove_file(f.repo.root.join("deleted/file")).unwrap();
    fs::remove_dir(f.repo.root.join("deleted")).unwrap();
    f.file("deleted", "outside the former directory\n");

    let reset = |directory: &str| act(&f.repo, Action::ResetTracking {
        root: f.repo.root.to_str().unwrap().into(), directory: Some(directory.into()),
    }).unwrap();
    reset("src [1]/");
    reset("deleted/");
    assert_eq!(f.repo.git.text(&["ls-files"]).unwrap(), "src [1]-other/ignored\nsrc [1]/nested/new");
    assert_eq!(f.repo.git.text(&["show", ":src [1]-other/ignored"]).unwrap(), "outside staged");
    assert_eq!(fs::read_to_string(f.repo.root.join("src [1]/nested/ignored")).unwrap(), "inside original\n");
    assert_eq!(fs::read_to_string(f.repo.root.join("deleted")).unwrap(), "outside the former directory\n");
}

#[test]
fn directory_conflict_actions_keep_the_merge_and_other_conflicts_in_progress() {
    let f = Fixture::new();
    fs::create_dir(f.repo.root.join("src")).unwrap();
    let paths = ["src/accept", "src/discard", "src-other"];
    for path in paths { f.file(path, "base\n"); }
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    for path in paths { f.file(path, "incoming\n"); }
    f.commit("topic");
    f.repo.git.write(&["switch", "main"]).unwrap();
    for path in paths { f.file(path, "current\n"); }
    let head = f.commit("main");
    assert!(f.repo.git.write(&["merge", "topic"]).is_err());
    let outside = fs::read(f.repo.root.join("src-other")).unwrap();

    act(&f.repo, Action::AcceptAllConflicts {
        expected_changes: f.repo.versioned_changes().unwrap().1, head: Some(head), incoming: true,
        directory: Some("src/".into()),
    }).unwrap();
    assert_eq!(f.repo.git.text(&["show", ":src/accept"]).unwrap(), "incoming");
    assert_eq!(act(&f.repo, discard_action(&f.repo, Some("src/"))).unwrap().outcome, OperationOutcome::Completed);

    assert_eq!(f.repo.operation(), Some("merge"));
    assert_eq!(f.repo.git.text(&["show", ":src/discard"]).unwrap(), "current");
    assert_eq!(fs::read(f.repo.root.join("src-other")).unwrap(), outside);
    let remaining = f.repo.status().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].path, "src-other");
    assert!(remaining[0].conflict);
}

#[test]
fn discard_all_aborts_rebase_before_restoring_files() {
    let f = Fixture::new();
    f.file("conflict", "base\n");
    f.file("tracked", "original\n");
    f.commit("initial");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    f.file("conflict", "topic\n");
    let topic = f.commit("topic change");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("conflict", "main\n");
    let main = f.commit("main change");
    f.repo.git.write(&["switch", "topic"]).unwrap();
    assert!(f.repo.git.write(&["rebase", "main"]).is_err());
    assert_eq!(f.repo.head().as_deref(), Some(main.as_str()));
    f.file("tracked", "edit during rebase\n");
    f.repo.git.write(&["add", "tracked"]).unwrap();
    let confirmed = discard_all_action(&f.repo);

    let lock = f.repo.git_dir.join("index.lock");
    fs::write(&lock, "").unwrap();
    let error = act(&f.repo, confirmed).unwrap_err();
    assert!(error.contains("中止に失敗"));
    assert_eq!(f.repo.operation(), Some("rebase"));
    assert_eq!(fs::read_to_string(f.repo.root.join("tracked")).unwrap(), "edit during rebase\n");
    fs::remove_file(lock).unwrap();

    assert_eq!(act(&f.repo, discard_all_action(&f.repo)).unwrap().outcome, OperationOutcome::Completed);
    assert_eq!(f.repo.operation(), None);
    assert_eq!(f.repo.head().as_deref(), Some(topic.as_str()));
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/topic"));
    assert!(f.repo.status().unwrap().is_empty());
    assert_eq!(fs::read_to_string(f.repo.root.join("conflict")).unwrap(), "topic\n");
}

#[test]
fn discard_all_includes_edits_restored_by_merge_abort() {
    let f = Fixture::new();
    f.file("conflict", "base\n");
    f.file("tracked", "original\n");
    f.commit("initial");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    f.file("conflict", "topic\n");
    f.commit("topic change");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("conflict", "main\n");
    let main = f.commit("main change");
    f.file("tracked", "edit before merging\n");

    assert!(f.repo.git.write(&["merge", "--autostash", "topic"]).is_err());
    assert_eq!(f.repo.operation(), Some("merge"));
    assert!(f.repo.git_dir.join("MERGE_AUTOSTASH").is_file());
    assert_eq!(fs::read_to_string(f.repo.root.join("tracked")).unwrap(), "original\n");

    assert_eq!(act(&f.repo, discard_all_action(&f.repo)).unwrap().outcome, OperationOutcome::Completed);
    assert_eq!(f.repo.operation(), None);
    assert_eq!(f.repo.head().as_deref(), Some(main.as_str()));
    assert_eq!(fs::read_to_string(f.repo.root.join("tracked")).unwrap(), "original\n");
    assert!(f.repo.status().unwrap().is_empty());
}

#[test]
fn discard_all_restores_the_parent_index_without_changing_the_submodule() {
    let child = Fixture::new();
    child.file("child.txt", "old\n");
    let old = child.commit("old child");
    child.file("child.txt", "new\n");
    let new = child.commit("new child");

    let f = Fixture::new();
    f.repo.git.write(&[
        "-c", "protocol.file.allow=always", "submodule", "add", "--",
        child.repo.root.to_str().unwrap(), "module",
    ]).unwrap();
    f.file("tracked", "original\n");
    f.commit("initial");
    f.repo.git.write(&["config", "submodule.recurse", "true"]).unwrap();
    let module = f.repo.root.join("module");
    let git = Git::new(&module);
    git.write(&["switch", "--detach", &old]).unwrap();
    f.repo.git.write(&["add", "module"]).unwrap();
    f.file("module/child.txt", "child edit\n");
    f.file("module/untracked", "keep\n");
    f.file("tracked", "parent edit\n");

    let result = act(&f.repo, discard_all_action(&f.repo)).unwrap();
    assert_eq!(result.outcome, OperationOutcome::DiscardedWithSubmodules { paths: vec!["module".into()] });
    assert_eq!(f.repo.git.text(&["rev-parse", ":module"]).unwrap(), new);
    assert_eq!(git.text(&["rev-parse", "HEAD"]).unwrap(), old);
    assert_eq!(fs::read_to_string(module.join("child.txt")).unwrap(), "child edit\n");
    assert_eq!(fs::read_to_string(module.join("untracked")).unwrap(), "keep\n");
    assert_eq!(fs::read_to_string(f.repo.root.join("tracked")).unwrap(), "original\n");
}

#[test]
fn discard_all_leaves_a_new_submodule_checkout_and_can_be_retried() {
    let child = Fixture::new();
    child.file("child.txt", "child content\n");
    child.commit("child");
    let f = Fixture::new();
    f.file(".gitmodules", "");
    f.file("tracked", "original\n");
    f.commit("initial");
    f.repo.git.write(&[
        "-c", "protocol.file.allow=always", "submodule", "add", "--",
        child.repo.root.to_str().unwrap(), "module",
    ]).unwrap();
    f.file("module/child.txt", "keep\n");

    let result = act(&f.repo, discard_file_action(&f.repo, "module")).unwrap();
    assert_eq!(result.outcome, OperationOutcome::DiscardedWithSubmodules { paths: vec!["module".into()] });
    assert!(f.repo.git.read(&["ls-files", "--", "module"]).unwrap().is_empty());
    assert!(f.repo.status().unwrap().iter().any(|file| file.path == "module/"));

    for _ in 0..2 {
        f.file("tracked", "parent edit\n");
        let result = act(&f.repo, discard_all_action(&f.repo)).unwrap();
        assert_eq!(result.outcome, OperationOutcome::DiscardedWithSubmodules { paths: vec!["module".into()] });
        assert!(f.repo.git.read(&["ls-files", "--", "module"]).unwrap().is_empty());
        assert_eq!(fs::read_to_string(f.repo.root.join("module/child.txt")).unwrap(), "keep\n");
        assert_eq!(fs::read_to_string(f.repo.root.join("tracked")).unwrap(), "original\n");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn discard_all_restores_files_and_directories_that_replaced_each_other() {
    let f = Fixture::new();
    f.file("was-file", "original file\n");
    fs::create_dir(f.repo.root.join("was-dir")).unwrap();
    f.file("was-dir/original", "original child\n");
    f.commit("initial");
    fs::remove_file(f.repo.root.join("was-file")).unwrap();
    fs::create_dir_all(f.repo.root.join("was-file/nested")).unwrap();
    f.file("was-file/nested/new", "untracked child\n");
    fs::remove_dir_all(f.repo.root.join("was-dir")).unwrap();
    f.file("was-dir", "untracked replacement\n");

    assert_eq!(act(&f.repo, discard_all_action(&f.repo)).unwrap().outcome, OperationOutcome::Completed);
    assert!(f.repo.status().unwrap().is_empty());
    assert_eq!(fs::read_to_string(f.repo.root.join("was-file")).unwrap(), "original file\n");
    assert_eq!(fs::read_to_string(f.repo.root.join("was-dir/original")).unwrap(), "original child\n");
}

#[test]
fn discard_all_reports_a_blocked_restore_without_deleting_ignored_contents() {
    let f = Fixture::new();
    f.file(".gitignore", "*.ignored\n");
    f.file("was-file", "original file\n");
    f.file("tracked", "original\n");
    f.commit("initial");
    fs::remove_file(f.repo.root.join("was-file")).unwrap();
    fs::create_dir(f.repo.root.join("was-file")).unwrap();
    f.file("was-file/keep.ignored", "keep\n");
    f.file("tracked", "discard\n");

    let error = act(&f.repo, discard_all_action(&f.repo)).unwrap_err();
    assert!(error.contains("フォルダ内に残したファイル"));
    assert!(error.contains("was-file"));
    assert_eq!(fs::read_to_string(f.repo.root.join("was-file/keep.ignored")).unwrap(), "keep\n");
    assert_eq!(fs::read_to_string(f.repo.root.join("tracked")).unwrap(), "original\n");
}

#[cfg(target_os = "macos")]
#[test]
fn discard_all_accepts_a_staged_path_after_a_case_only_directory_rename() {
    let f = Fixture::new();
    f.file("tracked.txt", "original\n");
    f.commit("initial");
    f.file("tracked.txt", "modified\n");

    let original = f.repo.root.join("NewFolder");
    let temporary = f.repo.root.join("rename-temp");
    let renamed = f.repo.root.join("newfolder");
    fs::create_dir(&original).unwrap();
    f.file("NewFolder/gitrin-discard-case-test.txt", "staged addition\n");
    f.repo.git.write(&["add", "--", "NewFolder"]).unwrap();
    fs::rename(&original, &temporary).unwrap();
    fs::rename(&temporary, &renamed).unwrap();
    if !original.exists() {
        // The temporary directory is on a case-sensitive volume.
        return;
    }

    let files = f.repo.status().unwrap();
    assert!(files.iter().any(|file| {
        file.path == "NewFolder/gitrin-discard-case-test.txt" && file.staged == 'A'
    }));
    act(&f.repo, discard_all_action(&f.repo)).unwrap();

    assert!(!renamed.join("gitrin-discard-case-test.txt").exists());
    assert_eq!(
        fs::read_to_string(f.repo.root.join("tracked.txt")).unwrap(),
        "original\n"
    );
    assert!(f.repo.status().unwrap().is_empty());
}

#[test]
fn commit_includes_whole_selected_paths_even_after_staging() {
    let f = Fixture::new();
    f.file("partial", "original\n");
    f.file("recreated", "original\n");
    f.commit("initial");
    f.file("partial", "staged\n");
    f.repo.git.write(&["add", "--", "partial"]).unwrap();
    f.file("partial", "unstaged\n");
    f.repo.git.write(&["rm", "--", "recreated"]).unwrap();
    f.file("recreated", "recreated in the worktree\n");
    f.file("new [file].txt", "include me\n");
    f.file("excluded.txt", "leave me out\n");

    act(
        &f.repo,
        Action::Commit {
            title: "selected changes".into(),
            body: String::new(),
            amend: false,
            include: vec![
                "new [file].txt".into(),
                "partial".into(),
                "recreated".into(),
            ],
            planned_lines: vec![],
            expected: None,
        },
    )
    .unwrap();

    assert_eq!(
        f.repo.git.text(&["show", "HEAD:partial"]).unwrap(),
        "unstaged"
    );
    assert_eq!(
        f.repo.git.text(&["show", "HEAD:new [file].txt"]).unwrap(),
        "include me"
    );
    assert_eq!(
        f.repo.git.text(&["status", "--short"]).unwrap(),
        "?? excluded.txt"
    );
}

#[test]
fn part_of_new_file_and_existing_mixed_index_can_be_staged_and_unstaged() {
    let f = Fixture::new();
    assert!(f.repo.history(None, 0, 2, None).unwrap().commits.is_empty());
    let path = "日本語 file.txt";
    f.file(path, "one\ntwo\nthree\n");
    partial(&f.repo, path, false, &["+one", "+three"]);
    assert_eq!(
        f.repo.git.text(&["show", &format!(":{path}")]).unwrap(),
        "one\nthree"
    );
    partial(&f.repo, path, true, &["+three"]);
    assert_eq!(
        f.repo.git.text(&["show", &format!(":{path}")]).unwrap(),
        "one"
    );
    f.commit("root");
    f.file(path, "ONE\ntwo\nthree\n");
    f.repo.git.write(&["add", "--", path]).unwrap();
    f.file(path, "ONE\nTWO\nTHREE\n");
    partial(&f.repo, path, false, &["-two", "+TWO"]);
    assert_eq!(
        f.repo.git.text(&["show", &format!(":{path}")]).unwrap(),
        "ONE\nTWO\nthree"
    );
    partial(&f.repo, path, true, &["-one", "+ONE"]);
    assert_eq!(
        f.repo.git.text(&["show", &format!(":{path}")]).unwrap(),
        "one\nTWO\nthree"
    );
    act(
        &f.repo,
        Action::Commit {
            title: "TWO only".into(),
            body: "".into(),
            amend: false,
            include: vec![],
            planned_lines: vec![],
            expected: None,
        },
    )
    .unwrap();
    assert_eq!(
        f.repo.git.text(&["show", &format!("HEAD:{path}")]).unwrap(),
        "one\nTWO\nthree"
    );
    assert_eq!(
        fs::read_to_string(f.repo.root.join(path)).unwrap(),
        "ONE\nTWO\nTHREE\n"
    );
}

#[test]
fn multiple_selected_hunks_on_a_deleted_file() {
    let f = Fixture::new();
    f.file("a", "a\nb\nc\n");
    f.commit("base");
    fs::remove_file(f.repo.root.join("a")).unwrap();
    partial(&f.repo, "a", false, &["-b"]);
    assert_eq!(f.repo.git.text(&["show", ":a"]).unwrap(), "a\nc");
    partial(&f.repo, "a", true, &["-b"]);
    assert_eq!(f.repo.git.text(&["show", ":a"]).unwrap(), "a\nb\nc");
}

#[test]
fn browses_other_refs_and_compares_without_changing_checkout() {
    let f = Fixture::new();
    f.file("a.txt", "base\n");
    #[cfg(unix)]
    f.file("  ", "literal path\n");
    let root = f.commit("root");
    let linked = f.link("feature");
    put(&linked.root, "b.txt", "feature\n");
    linked.git.write(&["add", "b.txt"]).unwrap();
    linked.git.write(&["commit", "-m", "feature"]).unwrap();
    let tip = linked.head().unwrap();
    f.repo.git.write(&["branch", "alias", &tip]).unwrap();
    assert_eq!(f.repo.common, linked.common);
    assert_ne!(f.repo.git_dir, linked.git_dir);
    assert_eq!(
        f.repo
            .branches()
            .unwrap()
            .iter()
            .filter(|branch| branch.oid == tip)
            .count(),
        2
    );

    let first = f.repo.history(None, 0, 1, None).unwrap();
    assert_eq!(first.commits[0].oid, tip);
    assert_eq!(first.next, Some(1));
    let second = f.repo.history(None, 1, 1, None).unwrap();
    assert_eq!(second.commits[0].oid, root);
    assert_eq!(second.next, None);
    assert_eq!(
        f.repo
            .history(
                None,
                0,
                2,
                Some(&Search::Text {
                    query: "説明".into()
                })
            )
            .unwrap()
            .commits[0]
            .oid,
        root
    );
    assert_eq!(
        f.repo
            .history(
                None,
                0,
                2,
                Some(&Search::Path {
                    query: "b.txt".into()
                })
            )
            .unwrap()
            .commits[0]
            .oid,
        tip
    );
    #[cfg(unix)]
    {
        let search = Search::Path { query: "  ".into() };
        let matches = f.repo.history(None, 0, 2, Some(&search)).unwrap().commits;
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].oid, root);
    }

    let source = DiffSource::Compare {
        before: Selection::Commit { oid: root.clone() },
        after: Selection::Commit { oid: tip.clone() },
    };
    assert_eq!(f.repo.files(&source).unwrap()[0].path, "b.txt");
    assert!(f
        .repo
        .diff(&source, "b.txt", None)
        .unwrap()
        .contains("+feature"));
    assert!(f
        .repo
        .diff(
            &DiffSource::Commit {
                oid: root.clone(),
                parent: 0
            },
            "a.txt",
            None
        )
        .unwrap()
        .contains("+base"));
    assert_eq!(f.repo.head().unwrap(), root);
    assert!(!f.repo.root.join("b.txt").exists());
    assert!(f.repo.status().unwrap().is_empty());

    act_with_plan(
        &f.repo,
        Action::Move {
            selection: Selection::Commit { oid: root.clone() },
            create_tracking: false,
        },
    )
    .unwrap();
    assert!(f.repo.branch().is_none());
    assert_eq!(f.repo.find_branch("refs/heads/main").unwrap().oid, root);
    let moved = act_with_plan(
        &f.repo,
        Action::Move {
            selection: Selection::Branch {
                reference: "refs/heads/feature".into(),
            },
            create_tracking: false,
        },
    )
    .unwrap();
    assert_eq!(Path::new(moved.worktree.as_deref().unwrap()), linked.root);
}

#[test]
fn successful_merge_updates_the_linked_worktree_without_requesting_its_window() {
    let f = Fixture::new();
    f.file("base", "base\n");
    f.commit("base");
    let linked = f.link("feature");
    put(&linked.root, "local", "local change\n");
    linked.git.write(&["add", "local"]).unwrap();
    linked.git.write(&["commit", "-m", "local"]).unwrap();
    let linked_head = linked.head().unwrap();
    f.file("incoming", "incoming change\n");
    let source = f.commit("incoming");

    let result = act_with_plan(
        &f.repo,
        Action::Merge {
            source: Selection::Commit { oid: source.clone() },
            target: "refs/heads/feature".into(),
            mode: MergeMode::Merge,
        },
    ).unwrap();

    assert_eq!(result.outcome, OperationOutcome::Completed);
    assert!(result.worktree.is_none());
    assert_eq!(f.repo.head().as_deref(), Some(source.as_str()));
    let merged = linked.head().unwrap();
    assert_eq!(linked.commit(&merged).unwrap().parents, [linked_head, source]);
}

#[test]
fn merge_targets_the_linked_worktree_and_resolves_each_block() {
    let f = Fixture::new();
    f.file("a", "base\n");
    f.commit("base");
    let linked = f.link("feature");
    f.file("a", "incoming\n");
    let from = f.commit("incoming");
    put(&linked.root, "a", "current\n");
    linked.git.write(&["commit", "-am", "current"]).unwrap();
    let linked_head = linked.head().unwrap();
    let result = act_with_plan(
        &f.repo,
        Action::Merge {
            source: Selection::Commit { oid: from.clone() },
            target: "refs/heads/feature".into(),
            mode: MergeMode::Merge,
        },
    ).unwrap();
    assert_eq!(result.outcome, OperationOutcome::Conflicts);
    assert_eq!(result.worktree.as_deref(), linked.root.to_str());
    assert_eq!(f.repo.head().unwrap(), from);
    let stopped = linked.snapshot().unwrap();
    assert_eq!(stopped.operation.as_deref(), Some("merge"));
    assert_eq!(stopped.merge_heads, [from.clone()]);
    assert!(stopped.changes.iter().any(|file| file.conflict));
    assert!(f.repo.snapshot().unwrap().merge_heads.is_empty());
    act(&linked, Action::Abort).unwrap();
    assert_eq!(linked.head().unwrap(), linked_head);
    assert!(linked.snapshot().unwrap().merge_heads.is_empty());
    assert_eq!(
        act_with_plan(
        &f.repo,
        Action::Merge {
            source: Selection::Commit { oid: from.clone() },
            target: "refs/heads/feature".into(),
            mode: MergeMode::Merge,
        }
        ).unwrap().outcome,
        OperationOutcome::Conflicts,
    );
    let expected = linked.conflict_text("a").unwrap();
    act(
        &linked,
        Action::Resolve {
            path: "a".into(),
            expected,
            block: 0,
            side: ConflictSide::Both,
        },
    )
    .unwrap();
    act(&linked, Action::MarkResolved { expected_version: None, path: "a".into() }).unwrap();
    let resolved = linked.snapshot().unwrap();
    assert_eq!(resolved.merge_heads, [from.clone()]);
    assert!(!resolved.changes.iter().any(|file| file.conflict));
    act(&linked, Action::Continue { expected_changes: None }).unwrap();
    assert!(linked.snapshot().unwrap().merge_heads.is_empty());
    assert_eq!(
        linked.commit(&linked.head().unwrap()).unwrap().parents,
        vec![linked_head, from]
    );
    assert_eq!(
        fs::read_to_string(linked.root.join("a")).unwrap(),
        "current\nincoming\n"
    );
}

#[test]
fn conflict_file_actions_can_reopen_clean_and_deleted_resolutions() {
    let f = Fixture::new();
    f.file("text", "base\n");
    f.file("deleted", "base\n");
    f.file("deleted locally", "base\n");
    f.file("auto", "base\n");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "incoming"]).unwrap();
    f.file("text", "incoming\n");
    fs::remove_file(f.repo.root.join("deleted")).unwrap();
    f.file("deleted locally", "incoming\n");
    f.file("auto", "incoming\n");
    f.commit("incoming");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("text", "current\n");
    f.file("deleted", "current\n");
    fs::remove_file(f.repo.root.join("deleted locally")).unwrap();
    let head = Some(f.commit("current"));
    assert!(f.repo.git.write(&["merge", "incoming"]).is_err());
    let change = |path: &str| f.repo.status().unwrap().into_iter().find(|file| file.path == path).unwrap();
    let conflict = |path, action| act(&f.repo, Action::ConflictFile { expected_changes: None, file: change(path), head: head.clone(), action }).unwrap();
    let reopen = |path: &str| act(&f.repo, Action::ReopenConflict { path: path.into(), head: head.clone() }).unwrap();

    assert_eq!(change("text").conflict_stages, 7);
    conflict("text", ConflictFileAction::Current);
    act(&f.repo, Action::MarkResolved { expected_version: None, path: "text".into() }).unwrap();
    let snapshot = f.repo.snapshot().unwrap();
    assert!(snapshot.resolved_conflicts.contains(&"text".to_owned()));
    assert!(!snapshot.changes.iter().any(|file| file.path == "text"));
    f.file("text", "subsequent work\n");
    reopen("text");
    assert!(change("text").conflict);
    assert_eq!(fs::read_to_string(f.repo.root.join("text")).unwrap(), "subsequent work\n");
    f.file(".gitattributes", "text conflict-marker-size=12\n");
    conflict("text", ConflictFileAction::Recreate);
    assert!(f.repo.conflict_text("text").unwrap().starts_with("<<<<<<<<<<<< "));
    fs::remove_file(f.repo.root.join(".gitattributes")).unwrap();
    conflict("text", ConflictFileAction::Incoming);
    conflict("text", ConflictFileAction::Unstage);
    assert_eq!(change("text").unstaged, 'M');
    assert_eq!(f.repo.git.text(&["show", ":text"]).unwrap(), "current");
    reopen("text");

    assert_eq!(change("deleted").conflict_stages, 3);
    let preview = f.repo.conflict_patch("deleted").unwrap();
    assert!(preview.contains("deleted file mode") && preview.contains("-current\n"));
    assert!(!preview.contains("Unmerged path"));
    conflict("deleted", ConflictFileAction::AcceptCurrent);
    assert!(!f.repo.status().unwrap().iter().any(|file| file.path == "deleted"));
    assert!(f.repo.diff(&DiffSource::Working { staged: true }, "deleted", None).unwrap().is_empty());
    reopen("deleted");

    assert_eq!(change("deleted locally").conflict_stages, 5);
    let preview = f.repo.conflict_patch("deleted locally").unwrap();
    assert!(preview.contains("new file mode") && preview.contains("+incoming\n"));
    fs::remove_file(f.repo.root.join("deleted locally")).unwrap();
    conflict("deleted locally", ConflictFileAction::AcceptCurrent);
    let snapshot = f.repo.snapshot().unwrap();
    assert!(snapshot.resolved_conflicts.iter().any(|path| path == "deleted locally"));
    assert!(!snapshot.changes.iter().any(|file| file.path == "deleted locally"));
    assert!(f.repo.diff(&DiffSource::Working { staged: true }, "deleted locally", None).unwrap().is_empty());

    // Stage an already-deleted file, then recover its original two index stages.
    fs::remove_file(f.repo.root.join("deleted")).unwrap();
    conflict("deleted", ConflictFileAction::Incoming);
    assert_eq!(change("deleted").staged, 'D');
    reopen("deleted");
    assert_eq!(change("deleted").conflict_stages, 3);
    assert!(!f.repo.root.join("deleted").exists());

    f.file("auto", "unstaged\n");
    act(&f.repo, Action::DiscardUnstaged { files: f.repo.status().unwrap(), head: head.clone(), all: true, directory: None }).unwrap();
    assert_eq!(f.repo.git.text(&["show", ":auto"]).unwrap(), "incoming");
    assert_eq!(fs::read_to_string(f.repo.root.join("auto")).unwrap(), "incoming\n");
    assert!(change("text").conflict && change("deleted").conflict);
    act(&f.repo, Action::Discard { file: change("text"), head: head.clone() }).unwrap();
    assert_eq!(fs::read_to_string(f.repo.root.join("text")).unwrap(), "current\n");
    act(&f.repo, Action::StageAllChanges { files: f.repo.status().unwrap(), head: head.clone(), unstage: true }).unwrap();
    assert!(f.repo.status().unwrap().iter().all(|file| !file.conflict && file.staged == '.'));
    assert_eq!(fs::read_to_string(f.repo.root.join("auto")).unwrap(), "incoming\n");
    reopen("deleted");
    act(&f.repo, Action::StageAllChanges { files: f.repo.status().unwrap(), head, unstage: false }).unwrap();
    assert!(f.repo.status().unwrap().iter().all(|file| !file.conflict));
    act(&f.repo, Action::Continue { expected_changes: None }).unwrap();
}

#[test]
fn a_conflicted_submodule_side_can_be_staged_without_touching_its_worktree() {
    let f = Fixture::new();
    f.file("base", "base\n");
    let base = f.commit("base");
    f.file("base", "ours\n");
    let ours = f.commit("ours");
    f.file("base", "theirs\n");
    let theirs = f.commit("theirs");
    let path = "sub,module";
    let worktree = f.repo.root.join(path);
    fs::create_dir(&worktree).unwrap();
    put(&worktree, "local", "kept");
    let entries = format!("160000 {base} 1\t{path}\n160000 {ours} 2\t{path}\n160000 {theirs} 3\t{path}\n");
    f.repo.git.input(&["update-index", "--index-info"], entries.as_bytes()).unwrap();
    let file = f.repo.status().unwrap().into_iter().find(|file| file.conflict).unwrap();
    assert!(file.submodule);
    act(&f.repo, Action::ConflictFile { expected_changes: None, file, head: Some(theirs.clone()), action: ConflictFileAction::Incoming }).unwrap();
    let index = f.repo.git.text(&["ls-files", "--stage", "--", path]).unwrap();
    assert_eq!(index, format!("160000 {theirs} 0\t{path}"));
    assert_eq!(fs::read_to_string(worktree.join("local")).unwrap(), "kept");
}

#[test]
fn accepts_regular_file_side_of_a_gitlink_conflict() {
    let f = Fixture::new();
    f.file("base", "incoming\n");
    let head = f.commit("base");
    let blob = f.repo.git.text(&["rev-parse", "HEAD:base"]).unwrap();
    let entries = format!("160000 {head} 2\tmixed\n100644 {blob} 3\tmixed\n");
    f.repo.git.input(&["update-index", "--index-info"], entries.as_bytes()).unwrap();
    let file = f.repo.status().unwrap().into_iter().find(|file| file.conflict).unwrap();
    assert!(file.submodule);
    act(&f.repo, Action::ConflictFile {
        expected_changes: None, file, head: Some(head), action: ConflictFileAction::AcceptIncoming,
    }).unwrap();
    assert_eq!(f.repo.git.text(&["ls-files", "--stage", "--", "mixed"]).unwrap(), format!("100644 {blob} 0\tmixed"));
    assert_eq!(fs::read(f.repo.root.join("mixed")).unwrap(), b"incoming\n");
}

#[test]
fn skip_and_quit_apply_only_to_the_current_git_operation() {
    let f = Fixture::new();
    f.file("a", "base\n");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "incoming"]).unwrap();
    f.file("a", "incoming\n");
    let incoming = f.commit("incoming");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("a", "current\n");
    let head = f.commit("current");
    assert!(f.repo.git.write(&["cherry-pick", &incoming]).is_err());
    assert!(act(&f.repo, Action::Skip { expected_changes: None, operation: "rebase".into() }).is_err());
    act(&f.repo, Action::Skip { expected_changes: None, operation: "cherry-pick".into() }).unwrap();
    assert_eq!(f.repo.head().unwrap(), head);
    assert!(f.repo.status().unwrap().is_empty());
    assert!(f.repo.git.write(&["merge", "incoming"]).is_err());
    let conflict = f.repo.conflict_text("a").unwrap();
    act(&f.repo, Action::Quit { operation: "merge".into() }).unwrap();
    assert_eq!(f.repo.operation(), None);
    assert_eq!(f.repo.conflict_text("a").unwrap(), conflict);
}

#[test]
fn revert_through_creates_one_commit_for_the_first_parent_range() {
    let f = Fixture::new();
    f.file("notes", "original\n");
    let base = f.commit("original");
    f.file("notes", "revised\n");
    let target = f.commit("revise notes");
    f.repo.git.write(&["switch", "-c", "side", &target]).unwrap();
    f.file("side", "from side branch\n");
    let side = f.commit("add side file");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("main", "from main branch\n");
    f.commit("add main file");
    f.repo.git.write(&["merge", "--no-ff", "--no-edit", "side"]).unwrap();
    let head = f.repo.head().unwrap();
    let revert = |oid: &str| {
        act_with_plan(&f.repo, Action::RevertThrough {
            oid: oid.into(),
            expected: HistoryTarget { branch: "refs/heads/main".into(), head: head.clone() },
        })
    };

    assert!(revert(&side).is_err());
    assert_eq!(f.repo.head().unwrap(), head);
    revert(&target).unwrap();
    let created = f.repo.commit(&f.repo.head().unwrap()).unwrap();
    assert_eq!(created.parents, [head]);
    assert_eq!(f.repo.git.text(&["diff", "--name-only", &base, &created.oid]).unwrap(), "");
    assert!(f.repo.status().unwrap().is_empty());
}

#[test]
fn revert_through_preserves_ignored_files_that_would_be_overwritten() {
    let f = Fixture::new();
    f.file("local", "tracked before the selected commit\n");
    f.commit("track local");
    f.repo.git.write(&["rm", "local"]).unwrap();
    f.file(".gitignore", "local\n");
    let target = f.commit("ignore local");
    f.file("notes", "new\n");
    let head = f.commit("add notes");
    f.file("local", "private working copy\n");

    let result = act_with_plan(&f.repo, Action::RevertThrough {
        oid: target,
        expected: HistoryTarget { branch: "refs/heads/main".into(), head: head.clone() },
    });
    assert!(result.is_err());
    assert_eq!(f.repo.head().unwrap(), head);
    assert_eq!(fs::read_to_string(f.repo.root.join("local")).unwrap(), "private working copy\n");
    assert!(f.repo.status().unwrap().is_empty());
}

#[test]
fn other_unpushed_count_excludes_head_and_all_remote_refs() {
    let f = Fixture::new();
    assert_eq!(f.repo.other_unpushed_count(None).unwrap(), 0);

    f.file("shared", "shared\n");
    f.commit("shared");
    f.repo.git.write(&["branch", "topic"]).unwrap();
    f.file("main", "main\n");
    let main = f.commit("main");
    f.repo.git.write(&["switch", "topic"]).unwrap();
    f.file("topic", "first topic commit\n");
    let published = f.commit("first topic commit");
    f.file("topic", "second topic commit\n");
    let topic = f.commit("second topic commit");
    f.repo.git.write(&["branch", "topic-copy"]).unwrap();

    assert_eq!(f.repo.unpushed_count(&main).unwrap(), 2);
    assert_eq!(f.repo.other_unpushed_count(Some(&main)).unwrap(), 2);
    assert_eq!(f.repo.other_unpushed_count(Some(&topic)).unwrap(), 1);
    assert_eq!(f.repo.other_unpushed_count(None).unwrap(), 4);

    f.repo.git.write(&["switch", "--detach", &topic]).unwrap();
    let detached = f.repo.snapshot().unwrap();
    assert!(detached.branch.is_none());
    assert_eq!(f.repo.other_unpushed_count(detached.head.as_deref()).unwrap(), 1);

    f.repo.git.write(&["update-ref", "refs/remotes/team/shared-topic", &published]).unwrap();
    assert_eq!(f.repo.unpushed_count(&main).unwrap(), 1);
    assert_eq!(f.repo.other_unpushed_count(Some(&main)).unwrap(), 1);
    f.repo.git.write(&["update-ref", "refs/remotes/origin/topic", &topic]).unwrap();
    assert_eq!(f.repo.other_unpushed_count(Some(&main)).unwrap(), 0);
}

#[test]
fn push_integrates_a_new_remote_tip_with_the_same_commit_plan_as_pull() {
    for (overlap, dirty, excluded, published) in [
        (false, false, false, false),
        (true, false, false, false),
        (false, true, false, false),
        (true, true, false, false),
        (false, true, true, false),
        (true, true, false, true),
    ] {
        let f = Fixture::new();
        f.file("shared", "base\n");
        f.commit("base");
        let remote_path = f.temp.path().join("remote");
        fs::create_dir(&remote_path).unwrap();
        let remote_git = Git::new(&remote_path);
        remote_git.write(&["init", "--bare", "-b", "main"]).unwrap();
        f.repo.git.write(&["remote", "add", "origin", remote_path.to_str().unwrap()]).unwrap();
        let push = |publish| Action::Push {
            remote: "origin".into(),
            reference: "refs/heads/main".into(),
            submodule_plan: None,
            publish,
        };
        let cancel = AtomicBool::new(false);
        f.repo.run_operation(push(true), None, &cancel).unwrap();
        let peer = gitrin_core::clone(remote_path.to_str().unwrap(), &f.temp.path().join("peer"), &cancel).unwrap();
        put(&peer.root, "shared", "remote\n");
        let saved_file_conflicts = overlap && dirty && !published;
        if saved_file_conflicts {
            put(&peer.root, "uncommitted", "remote work\n");
        }
        peer.git.write(&["add", "-A"]).unwrap();
        peer.git.write(&[
            "-c", "user.name=Peer", "-c", "user.email=peer@example.invalid",
            "-c", "commit.gpgsign=false", "commit", "-m", "remote",
        ]).unwrap();
        peer.git.write(&["push", "origin", "main"]).unwrap();
        let incoming = peer.head().unwrap();
        f.file(if overlap { "shared" } else { "local" }, "local\n");
        let local = f.commit("local");
        if published {
            f.repo.git.write(&["update-ref", "refs/remotes/origin/main", &local]).unwrap();
        }
        if dirty {
            f.file("uncommitted", "planned work\n");
        }

        let plan = dirty.then(|| {
            let mut plan = auto_plan(&f.repo);
            if excluded {
                plan.include.clear();
            }
            plan
        });
        let result = f.repo.run_operation(push(false), plan, &cancel).unwrap();
        if excluded {
            assert!(matches!(result.outcome, OperationOutcome::Organize { paths, .. } if paths == ["uncommitted"]));
            assert_eq!(f.repo.head().as_ref(), Some(&local));
            assert_eq!(remote_git.text(&["rev-parse", "main"]).unwrap(), incoming);
            assert_eq!(fs::read_to_string(f.repo.root.join("uncommitted")).unwrap(), "planned work\n");
            continue;
        }
        assert_eq!(result.saved.is_some(), dirty);
        let local_tip = result.saved.unwrap_or(local);
        if overlap {
            assert_eq!(result.outcome, OperationOutcome::Conflicts);
            assert_eq!(remote_git.text(&["rev-parse", "main"]).unwrap(), incoming);
            let pending = result.push_after_pull.unwrap();
            assert!(matches!(&pending.integration, gitrin_core::model::PullConflict::Merge { heads } if heads == &[incoming.clone()]));
            assert_eq!(pending.target.head, local_tip);
            assert_eq!(f.repo.operation(), Some("merge"));
            assert_eq!(f.repo.head().as_ref(), Some(&local_tip));
            f.file("shared", "resolved\n");
            f.repo.git.write(&["add", "shared"]).unwrap();
            if saved_file_conflicts {
                assert!(f.repo.status().unwrap().iter().any(|file| file.path == "uncommitted" && file.conflict));
                f.file("uncommitted", "planned work\n");
                f.repo.git.write(&["add", "uncommitted"]).unwrap();
            }
            let (_, expected_changes) = f.repo.versioned_changes().unwrap();
            let resumed = f.repo.run_operation(
                Action::ContinuePush { expected_changes, pending, skip: false }, None, &cancel,
            ).unwrap();
            assert_eq!(resumed.outcome, OperationOutcome::Completed);
        } else {
            assert_eq!(result.outcome, OperationOutcome::Completed);
        }
        let head = f.repo.head().unwrap();
        if overlap {
            assert_eq!(f.repo.commit(&head).unwrap().parents, [local_tip, incoming]);
        } else {
            f.repo.git.read(&["merge-base", "--is-ancestor", &incoming, &head]).unwrap();
            assert!(f.repo.git.read(&["merge-base", "--is-ancestor", &local_tip, &head]).is_err());
            assert_eq!(f.repo.git.text(&["rev-list", "--merges", &format!("{incoming}..{head}")]).unwrap(), "");
        }
        assert_eq!(remote_git.text(&["rev-parse", "main"]).unwrap(), head);
        if dirty {
            assert_eq!(remote_git.text(&["show", "main:uncommitted"]).unwrap(), "planned work");
        }
        assert!(f.repo.operation().is_none());
    }
}

#[test]
fn remote_fetch_pull_push_and_published_rewrite_protection() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    let initial = f.commit("initial");
    assert_eq!(f.repo.unpushed_commits(&initial).unwrap(), [initial.clone()]);
    assert_eq!(f.repo.unpushed_count(&initial).unwrap(), 1);
    let remote_dir = f.temp.path().join("remote");
    fs::create_dir(&remote_dir).unwrap();
    let remote = Git::new(&remote_dir);
    remote.write(&["init", "--bare", "-b", "main"]).unwrap();
    f.repo
        .git
        .write(&["remote", "add", "origin", remote_dir.to_str().unwrap()])
        .unwrap();
    act(
        &f.repo,
        Action::Push {
            remote: "origin".into(),
            reference: "refs/heads/main".into(),
            submodule_plan: None,
            publish: true,
        },
    )
    .unwrap();
    assert_eq!(remote.text(&["rev-parse", "main"]).unwrap(), initial);
    assert!(f.repo.unpushed_commits(&initial).unwrap().is_empty());
    assert_eq!(f.repo.unpushed_count(&initial).unwrap(), 0);
    f.file("a", "published\n");
    let published = f.commit("second");
    assert_eq!(f.repo.unpushed_commits(&published).unwrap(), [published.clone()]);
    act(&f.repo, Action::Undo { expected: None }).unwrap();
    assert_eq!(f.repo.head().as_deref(), Some(initial.as_str()));
    let published = f.commit("second");
    act(
        &f.repo,
        Action::Push {
            remote: "origin".into(),
            reference: "refs/heads/main".into(),
            submodule_plan: None,
            publish: false,
        },
    )
    .unwrap();
    assert!(act(&f.repo, Action::Undo { expected: None }).unwrap_err().contains("公開済み"));
    assert!(act(
        &f.repo,
        Action::Commit {
            title: "edit".into(),
            body: "".into(),
            amend: true,
            include: vec![],
            planned_lines: vec![],
            expected: None,
        }
    )
    .unwrap_err()
    .contains("公開済み"));
    let clone_dir = f.temp.path().join("clone");
    let clone = gitrin_core::clone(
        remote_dir.to_str().unwrap(),
        &clone_dir,
        &AtomicBool::new(false),
    )
    .unwrap();
    put(&f.repo.root, "a", "remote next\n");
    let next = f.commit("third");
    act(
        &f.repo,
        Action::Push {
            remote: "origin".into(),
            reference: "refs/heads/main".into(),
            submodule_plan: None,
            publish: false,
        },
    )
    .unwrap();
    act(&clone, Action::Fetch).unwrap();
    assert_eq!(clone.head().unwrap(), published);
    act_with_plan(
        &clone,
        Action::Pull {
            remote: "origin".into(),
            reference: "refs/heads/main".into(),
        },
    )
    .unwrap();
    assert_eq!(clone.head().unwrap(), next);
}

#[test]
fn fetch_removes_deleted_remote_branches_from_graph_refs() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    let main = f.commit("initial");
    f.repo.git.write(&["branch", "topic"]).unwrap();
    f.file("a", "remote branch only\n");
    let deleted_tip = f.commit("deleted branch tip");
    f.repo.git.write(&["reset", "--hard", &main]).unwrap();
    let remote_dir = f.temp.path().join("remote");
    let remote = Git::new(&remote_dir);
    f.repo.git.write(&["init", "--bare", "-b", "main", remote_dir.to_str().unwrap()]).unwrap();
    f.repo.git.write(&["remote", "add", "upstream", remote_dir.to_str().unwrap()]).unwrap();
    let deleted = format!("{deleted_tip}:refs/heads/topic");
    f.repo.git.write(&["push", "upstream", "main", &deleted]).unwrap();
    let tracking = "refs/remotes/upstream/topic";
    assert_eq!(f.repo.find_branch(tracking).unwrap().oid, deleted_tip);
    remote.write(&["update-ref", "-d", "refs/heads/topic"]).unwrap();

    act(&f.repo, Action::Fetch).unwrap();

    let branches = f.repo.snapshot().unwrap().branches;
    assert!(!branches.iter().any(|branch| branch.reference == tracking));
    for reference in ["refs/heads/topic", "refs/remotes/upstream/main"] {
        assert_eq!(branches.iter().find(|branch| branch.reference == reference).unwrap().oid, main);
    }
    assert!(!f.repo.history(None, 0, 20, None).unwrap().commits.iter().any(|commit| commit.oid == deleted_tip));
}

#[test]
fn fetch_preserves_local_refs_mapped_by_custom_refspecs() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    let main = f.commit("initial");
    let remote_dir = f.temp.path().join("remote");
    f.repo.git.write(&["init", "--bare", "-b", "main", remote_dir.to_str().unwrap()]).unwrap();
    f.repo.git.write(&["remote", "add", "origin", remote_dir.to_str().unwrap()]).unwrap();
    f.repo.git.write(&["push", "origin", "main"]).unwrap();

    for refspec in ["refs/heads/mirrored/*:refs/heads/mirrored/*", "refs/tags/*:refs/tags/*"] {
        f.repo.git.write(&["config", "--add", "remote.origin.fetch", refspec]).unwrap();
    }
    f.repo.git.write(&["branch", "mirrored/local"]).unwrap();
    f.repo.git.write(&["tag", "local-tag"]).unwrap();

    act(&f.repo, Action::Fetch).unwrap();

    for reference in ["refs/heads/mirrored/local", "refs/tags/local-tag"] {
        assert_eq!(f.repo.git.text(&["rev-parse", "--verify", reference]).unwrap(), main);
    }
}

#[test]
fn fetch_keeps_recursive_updates_without_pruning_submodule_refs() {
    let f = Fixture::new();
    let source = Fixture::new();
    source.file("a", "initial\n");
    let first = source.commit("initial");
    f.repo.git.write(&[
        "-c", "protocol.file.allow=always", "submodule", "add", "--",
        source.repo.root.to_str().unwrap(), "module",
    ]).unwrap();
    f.commit("add submodule");
    f.repo.git.write(&["remote", "add", "origin", "."]).unwrap();
    f.repo.git.write(&["config", "fetch.recurseSubmodules", "true"]).unwrap();
    let module = Repository::open(&f.repo.root.join("module")).unwrap();
    module.git.write(&["config", "--add", "remote.origin.fetch", "refs/tags/*:refs/tags/*"]).unwrap();
    module.git.write(&["tag", "local-tag"]).unwrap();
    source.file("a", "next\n");
    let next = source.commit("next");

    act(&f.repo, Action::Fetch).unwrap();

    assert_eq!(module.find_branch("refs/remotes/origin/main").unwrap().oid, next);
    assert_eq!(module.git.text(&["rev-parse", "--verify", "refs/tags/local-tag"]).unwrap(), first);
}

#[test]
fn squash_candidates_stop_at_published_commits_and_merges() {
    let f = Fixture::new();
    f.file("base", "base\n");
    let base = f.commit("base");
    f.repo.git.write(&["branch", "side", &base]).unwrap();
    f.file("main", "main\n");
    let main = f.commit("main");
    f.repo.git.write(&["switch", "side"]).unwrap();
    f.file("side", "side\n");
    let side = f.commit("side");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.repo.git.write(&["merge", "--no-edit", "side"]).unwrap();
    let merge = f.repo.head().unwrap();
    f.file("a", "first\n");
    let first = f.commit("first");
    f.file("b", "second\n");
    let second = f.commit("second");
    f.file("c", "third\n");
    let third = f.commit("third");
    let expected = HistoryTarget { branch: "refs/heads/main".into(), head: third.clone() };
    assert_eq!(f.repo.squash_candidates(&expected).unwrap(), [third.clone(), second.clone(), first.clone()]);
    assert!(f.repo.squash_messages(&expected, &[third.clone(), first.clone()]).is_err());
    for excluded in [&main, &side, &merge] {
        assert!(f.repo.squash_messages(&expected, &[first.clone(), excluded.clone()]).is_err());
    }

    f.repo.git.write(&["update-ref", "refs/remotes/origin/main", &first]).unwrap();
    assert_eq!(f.repo.squash_candidates(&expected).unwrap(), [third.clone(), second.clone()]);
    assert!(f.repo.squash_messages(&expected, &[second.clone(), first.clone()]).is_err());
    let commits = vec![second, third.clone()];
    let messages = f.repo.squash_messages(&expected, &commits).unwrap();
    assert_eq!(messages.iter().map(|draft| draft.title.as_str()).collect::<Vec<_>>(), ["third", "second"]);

    // A branch at the same commit still has a different rewrite target.
    f.repo.git.write(&["switch", "-c", "other"]).unwrap();
    let squash = |expected| Action::Squash {
        expected: Some(expected), commits: commits.clone(), title: "combined".into(), body: String::new(),
    };
    assert!(act(&f.repo, squash(expected.clone())).unwrap_err().contains("履歴が変わりました"));
    assert_eq!(f.repo.head().as_deref(), Some(third.as_str()));
    f.repo.git.write(&["switch", "main"]).unwrap();
    act(&f.repo, squash(expected)).unwrap();
    let combined = f.repo.commit(&f.repo.head().unwrap()).unwrap();
    assert_eq!(combined.title, "combined");
    assert_eq!(combined.parents, [first]);
    assert_eq!(f.repo.git.text(&["diff", "--name-only", &third, "HEAD"]).unwrap(), "");
}

#[test]
fn undo_squash_revert_and_shared_stash() {
    let f = Fixture::new();
    f.file("a", "first\n");
    let first = f.commit("first");
    f.file("a", "second\n");
    let second = f.commit("second");
    f.file("a", "third\n");
    let third = f.commit("third");
    f.file("a", "fourth\n");
    let fourth = f.commit("fourth");
    assert!(!fourth.is_empty());
    let undo = act(&f.repo, Action::Undo { expected: None }).unwrap();
    assert_eq!(undo.draft.unwrap().title, "fourth");
    assert_eq!(f.repo.head().unwrap(), third);
    f.repo.git.write(&["reset", "--hard"]).unwrap();
    act(
        &f.repo,
        Action::Squash {
            expected: None,
            commits: vec![second, third],
            title: "both".into(),
            body: "details".into(),
        },
    )
    .unwrap();
    let combined = f.repo.commit(&f.repo.head().unwrap()).unwrap();
    assert_eq!(combined.title, "both");
    assert_eq!(combined.parents, vec![first]);
    act_with_plan(
        &f.repo,
        Action::Revert {
            oid: combined.oid,
            parent: None,
        },
    )
    .unwrap();
    assert_eq!(f.repo.git.text(&["show", "HEAD:a"]).unwrap(), "first");

    let linked = f.link("other");
    f.file("untracked", "saved\n");
    act(
        &f.repo,
        Action::StashSave {
            name: "example".into(),
        },
    )
    .unwrap();
    let stash = linked.stashes().unwrap().pop().unwrap();
    assert!(stash.title.contains("On main: example"));
    assert_eq!(Path::new(stash.worktree.as_deref().unwrap()), f.repo.root);
    act_with_plan(
        &linked,
        Action::StashApply {
            oid: stash.oid.clone(),
        },
    )
    .unwrap();
    assert_eq!(
        decode(&fs::read(linked.root.join("untracked")).unwrap()),
        "saved\n"
    );
    act(&linked, Action::StashDrop { oid: stash.oid }).unwrap();
    assert!(f.repo.stashes().unwrap().is_empty());
}

#[test]
fn root_undo_restores_the_initial_index_and_draft() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    f.commit("initial title");
    let result = act(&f.repo, Action::Undo { expected: None }).unwrap();
    assert_eq!(result.draft.unwrap().title, "initial title");
    assert!(f.repo.head().is_none());
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/main"));
    assert_eq!(f.repo.status().unwrap()[0].staged, 'A');
}

#[test]
fn reword_preserves_merge_topology_worktree_and_index_and_protects_published_history() {
    let f = Fixture::new();
    let git = &f.repo.git;
    f.file("base", "base");
    let base = f.commit("base");
    git.write(&["branch", "side"]).unwrap();
    f.file("main", "old content");
    let target = f.commit("old title");
    f.file("later", "later");
    let main_tip = f.commit("later commit");
    git.write(&["switch", "side"]).unwrap();
    f.file("side", "side");
    let side = f.commit("side commit");
    git.write(&["switch", "main"]).unwrap();
    git.write(&["merge", "--no-ff", "--no-edit", "side"]).unwrap();
    let head = f.repo.head().unwrap();
    let original_merge = f.repo.commit(&head).unwrap();
    let tree = git.text(&["rev-parse", "HEAD^{tree}"]).unwrap();

    f.file("main", "staged content");
    git.write(&["add", "main"]).unwrap();
    f.file("main", "unstaged content");
    let index = git.text(&["write-tree"]).unwrap();
    let status = f.repo.status().unwrap();
    let action = Action::Reword {
        oid: target.clone(),
        expected: HistoryTarget { branch: "refs/heads/main".into(), head: head.clone() },
        title: "新しいタイトル".into(),
        body: "新しい本文".into(),
    };

    git.write(&["update-ref", "refs/remotes/origin/main", &head]).unwrap();
    assert!(act(&f.repo, action.clone()).unwrap_err().contains("公開済み"));
    assert_eq!(f.repo.head().as_deref(), Some(head.as_str()));
    git.write(&["update-ref", "-d", "refs/remotes/origin/main"]).unwrap();
    act(&f.repo, action.clone()).unwrap();

    let updated_merge = f.repo.commit(&f.repo.head().unwrap()).unwrap();
    assert_ne!(updated_merge.oid, head);
    assert_eq!(updated_merge.parents[1], side);
    assert_eq!(updated_merge.title, original_merge.title);
    let later = f.repo.commit(&updated_merge.parents[0]).unwrap();
    assert_ne!(later.oid, main_tip);
    assert_eq!(later.title, "later commit");
    let edited = f.repo.commit(&later.parents[0]).unwrap();
    assert_eq!(edited.parents, vec![base]);
    assert_eq!(edited.title, "新しいタイトル");
    assert_eq!(edited.body, "新しい本文");
    assert_eq!(
        git.text(&["rev-parse", &format!("{target}^{{tree}}")]).unwrap(),
        git.text(&["rev-parse", &format!("{}^{{tree}}", edited.oid)]).unwrap()
    );
    assert_eq!(git.text(&["rev-parse", "HEAD^{tree}"]).unwrap(), tree);
    assert_eq!(git.text(&["write-tree"]).unwrap(), index);
    assert_eq!(f.repo.status().unwrap(), status);
    assert_eq!(fs::read_to_string(f.repo.root.join("main")).unwrap(), "unstaged content");
    assert!(act(&f.repo, action).unwrap_err().contains("履歴が変わりました"));
}

#[test]
fn create_local_branch_tracks_selected_remote_without_switching() {
    let f = Fixture::new();
    f.file("initial", "base");
    let tip = f.commit("remote tip");
    f.file("initial", "local change");
    f.commit("local tip");
    let git = &f.repo.git;
    let reference = "refs/remotes/team/feature/topic";
    git.write(&["remote", "add", "team", "."]).unwrap();
    git.write(&["update-ref", reference, &tip]).unwrap();
    git.write(&["config", "branch.autoSetupMerge", "false"]).unwrap();
    let action = Action::CreateBranch {
        name: "my-topic".into(),
        start: Some(Selection::Branch { reference: reference.into() }),
    };
    act(&f.repo, action.clone()).unwrap();
    assert!(act(&f.repo, action).is_err());
    let branch = f.repo.find_branch("refs/heads/my-topic").unwrap();
    assert_eq!(branch.oid, tip);
    assert_eq!(branch.upstream.as_deref(), Some(reference));
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/main"));
}

#[test]
fn worktrees_can_reuse_a_local_branch_or_start_from_a_selected_ref() {
    let f = Fixture::new();
    f.file("initial", "base");
    let base = f.commit("base");
    let git = &f.repo.git;
    git.write(&["branch", "available", &base]).unwrap();
    git.write(&["branch", "in-use", &base]).unwrap();
    let occupied = f.temp.path().join("occupied");
    git.write(&["worktree", "add", occupied.to_str().unwrap(), "in-use"]).unwrap();
    f.file("initial", "current");
    let current = f.commit("current HEAD");
    f.file("initial", "uncommitted");
    let remote = "refs/remotes/team/feature/topic";
    git.write(&["remote", "add", "team", "."]).unwrap();
    git.write(&["update-ref", remote, &base]).unwrap();
    git.write(&["config", "branch.autoSetupMerge", "false"]).unwrap();

    let original = f.repo.snapshot().unwrap();
    for (branch, source) in [
        ("available", None),
        ("from-occupied", Some("refs/heads/in-use")),
        ("from-remote", Some(remote)),
    ] {
        let path = f.temp.path().join(format!("tree-{branch}"));
        let result = act(&f.repo, Action::AddWorktree {
            path: path.to_str().unwrap().into(),
            branch: branch.into(),
            create: source.is_some(),
            source: source.map(str::to_owned),
            open_in_new_window: Some(false),
        }).unwrap();
        assert_eq!(result.worktree.as_deref(), path.to_str());
        let tree = Repository::open(&path).unwrap();
        let snapshot = tree.snapshot().unwrap();
        assert_ne!(snapshot.root, original.root);
        assert_eq!(snapshot.repository, original.repository);
        let reference = format!("refs/heads/{branch}");
        assert_eq!(tree.branch().as_deref(), Some(reference.as_str()));
        assert_eq!(tree.head().as_deref(), Some(base.as_str()));
        assert_eq!(f.repo.find_branch(&reference).unwrap().upstream.as_deref(), source.filter(|source| *source == remote));
    }
    assert_eq!(f.repo.head().as_deref(), Some(current.as_str()));
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/main"));
    assert_eq!(fs::read_to_string(f.repo.root.join("initial")).unwrap(), "uncommitted");
}

#[test]
fn graph_changes_summary_reads_each_worktrees_own_index_and_merge_state() {
    let f = Fixture::new();
    f.file("tracked", "base\n");
    let base = f.commit("base");
    let topic = f.link("topic");
    let _clean = f.link("clean");
    let detached = f.temp.path().join("detached");
    f.repo.git.write(&["worktree", "add", "--detach", detached.to_str().unwrap(), &base]).unwrap();
    let detached = Repository::open(&detached).unwrap();

    fs::write(topic.root.join("tracked"), "topic\n").unwrap();
    topic.git.write(&["add", "tracked"]).unwrap();
    fs::write(topic.root.join("untracked"), "new\n").unwrap();
    f.file("tracked", "main\n");
    let main = f.commit("main");
    fs::write(detached.root.join("tracked"), "detached\n").unwrap();
    detached.git.write(&["commit", "-am", "detached"]).unwrap();
    assert!(detached.git.write(&["merge", &main]).is_err());
    f.file("local-only", "new\n");

    let summaries = f.repo.other_worktree_changes().unwrap();
    assert_eq!(summaries.len(), 2);
    let dirty = summaries.iter().find(|summary| Path::new(&summary.path) == topic.root).unwrap();
    assert_eq!(dirty.branch.as_deref(), Some("refs/heads/topic"));
    assert_eq!(dirty.head.as_deref(), Some(base.as_str()));
    assert_eq!((dirty.count, dirty.conflicts, dirty.merging), (2, 0, false));
    let conflict = summaries.iter().find(|summary| Path::new(&summary.path) == detached.root).unwrap();
    assert_eq!(conflict.branch, None);
    assert_eq!((conflict.count, conflict.conflicts, conflict.merging), (1, 1, true));
    assert_eq!(conflict.merge_heads, [main]);
}

#[test]
fn rejected_worktree_creation_preserves_destination_and_existing_refs() {
    let f = Fixture::new();
    f.file("initial", "base");
    let base = f.commit("base");
    let directory = f.temp.path().join("taken");
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("keep"), "user file").unwrap();
    let add = |path: &Path, branch: &str, source: &str| Action::AddWorktree {
        path: path.to_str().unwrap().into(),
        branch: branch.into(),
        create: true,
        source: Some(source.into()),
        open_in_new_window: Some(false),
    };
    assert!(act(&f.repo, add(&directory, "new", "refs/heads/main")).is_err());
    assert!(f.repo.find_branch("refs/heads/new").is_err());
    assert_eq!(fs::read_to_string(directory.join("keep")).unwrap(), "user file");
    let unused = f.temp.path().join("unused");
    assert!(act(&f.repo, add(&unused, "new", "refs/heads/removed")).is_err());
    assert!(act(&f.repo, add(&unused, "main", "refs/heads/main")).is_err());
    assert!(!unused.exists());
    assert_eq!(f.repo.find_branch("refs/heads/main").unwrap().oid, base);
    assert_eq!(f.repo.worktrees().unwrap().len(), 1);
}

#[test]
fn branch_left_by_failed_checkout_can_be_reused_for_worktree_creation() {
    let f = Fixture::new();
    f.file("initial", "base");
    let base = f.commit("base");
    let registered = f.link("registered");
    fs::remove_dir_all(&registered.root).unwrap();
    let error = act(&f.repo, Action::AddWorktree {
        path: registered.root.to_str().unwrap().into(),
        branch: "retry".into(),
        create: true,
        source: Some("refs/heads/main".into()),
        open_in_new_window: Some(false),
    }).unwrap_err();
    assert!(error.contains("ブランチ「retry」が存在します"), "{error}");
    assert_eq!(f.repo.find_branch("refs/heads/retry").unwrap().oid, base);
    assert!(!registered.root.exists());

    let path = f.temp.path().join("available");
    act(&f.repo, Action::AddWorktree {
        path: path.to_str().unwrap().into(),
        branch: "retry".into(),
        create: false,
        source: None,
        open_in_new_window: Some(false),
    }).unwrap();
    assert_eq!(Repository::open(&path).unwrap().branch().as_deref(), Some("refs/heads/retry"));
}

#[test]
fn branch_operations_and_cherry_pick_keep_other_worktrees_usable() {
    let f = Fixture::new();
    f.file("initial", "base\n");
    let base = f.commit("base");
    act(
        &f.repo,
        Action::CreateBranch {
            name: "topic".into(),
            start: Some(Selection::Commit { oid: base.clone() }),
        },
    )
    .unwrap();
    act(
        &f.repo,
        Action::RenameBranch {
            branch: "refs/heads/topic".into(),
            name: "renamed".into(),
        },
    )
    .unwrap();
    let path = f.temp.path().join("tree");
    let tree_name = path.to_str().unwrap().to_owned();
    act(
        &f.repo,
        Action::AddWorktree {
            path: tree_name.clone(),
            branch: "renamed".into(),
            create: false,
            source: None,
            open_in_new_window: None,
        },
    )
    .unwrap();
    let linked = Repository::open(&path).unwrap();
    f.file("new", "picked\n");
    let change = f.commit("new work");
    act_with_plan(
        &linked,
        Action::CherryPick {
            oid: change,
            parent: None,
        },
    )
    .unwrap();
    assert_eq!(linked.git.text(&["show", "HEAD:new"]).unwrap(), "picked");
    act_with_plan(
        &f.repo,
        Action::Merge {
            source: Selection::Branch {
                reference: "refs/heads/renamed".into(),
            },
            target: "refs/heads/main".into(),
            mode: MergeMode::Merge,
        },
    )
    .unwrap();
    act(
        &f.repo,
        Action::RemoveWorktree {
            path: linked.root.to_str().unwrap().into(),
        },
    )
    .unwrap();
    let preview = f.repo.branch_deletion_preview("refs/heads/renamed").unwrap();
    assert!(preview.removed.is_empty());
    assert!(!preview.force);
    act(
        &f.repo,
        Action::DeleteBranch {
            branch: "refs/heads/renamed".into(),
            preview: preview.version,
        },
    )
    .unwrap();
    assert!(!path.exists());
}

#[test]
fn unmerged_branch_deletion_revalidates_the_preview() {
    let f = Fixture::new();
    f.file("sample", "base\n");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    f.file("sample", "topic\n");
    let tip = f.commit("topic");
    let reference = "refs/heads/topic";
    let preview = || f.repo.branch_deletion_preview(reference);
    let delete = |version| act(&f.repo, Action::DeleteBranch { branch: reference.into(), preview: version });

    assert!(preview().is_err());
    f.repo.git.write(&["switch", "--detach", &tip]).unwrap();
    f.repo.git.write(&["switch", "main"]).unwrap();
    let isolated = preview().unwrap();
    assert!(isolated.force);
    assert_eq!(isolated.removed, [tip.clone()]);

    f.repo.git.write(&["branch", "copy", "topic"]).unwrap();
    let shared = preview().unwrap();
    assert!(shared.force);
    assert!(shared.removed.is_empty());
    assert!(delete(isolated.version).is_err());
    f.repo.git.write(&["switch", "topic"]).unwrap();
    f.file("sample", "new topic\n");
    let new_tip = f.commit("new topic");
    f.repo.git.write(&["switch", "main"]).unwrap();
    assert!(delete(shared.version).is_err());
    let current = preview().unwrap();
    assert_eq!(current.removed, [new_tip]);

    delete(current.version).unwrap();
    assert!(f.repo.find_branch(reference).is_err());
    assert_eq!(f.repo.find_branch("refs/heads/copy").unwrap().oid, tip);
}

#[test]
fn stash_conflict_can_be_aborted_and_reapplied() {
    let f = Fixture::new();
    f.file("sample", "base\n");
    f.commit("base");
    f.file("sample", "stash\n");
    f.file("untracked", "stash file\n");
    act(
        &f.repo,
        Action::StashSave {
            name: "sample".into(),
        },
    )
    .unwrap();
    let stash = f.repo.stashes().unwrap().pop().unwrap();
    f.file("sample", "worktree\n");
    f.commit("worktree");
    let apply = || {
        act_with_plan(
            &f.repo,
            Action::StashApply {
                oid: stash.oid.clone(),
            },
        )
    };
    assert_eq!(apply().unwrap().outcome, OperationOutcome::Conflicts);
    assert_eq!(f.repo.operation(), Some("stash"));
    act(&f.repo, Action::Abort).unwrap();
    assert!(f.repo.status().unwrap().is_empty(), "{:?}", f.repo.status());
    assert_eq!(
        fs::read_to_string(f.repo.root.join("sample")).unwrap(),
        "worktree\n"
    );
    assert_eq!(apply().unwrap().outcome, OperationOutcome::Conflicts);
    let expected = f.repo.conflict_text("sample").unwrap();
    act(
        &f.repo,
        Action::Resolve {
            path: "sample".into(),
            expected,
            block: 0,
            side: ConflictSide::Incoming,
        },
    )
    .unwrap();
    act(
        &f.repo,
        Action::MarkResolved {
            expected_version: None,
            path: "sample".into(),
        },
    )
    .unwrap();
    act(&f.repo, Action::Continue { expected_changes: None }).unwrap();
    assert!(f.repo.operation().is_none());
    assert_eq!(
        fs::read_to_string(f.repo.root.join("sample")).unwrap(),
        "stash\n"
    );
    assert_eq!(f.repo.stashes().unwrap().len(), 1);
}

#[test]
fn bulk_staging_rechecks_the_selection_and_restores_both_paths_of_a_rename() {
    let f = Fixture::new();
    f.file("before rename.txt", "original\n");
    f.file("staged deletion.txt", "delete me\n");
    f.commit("initial");
    f.repo
        .git
        .write(&["mv", "--", "before rename.txt", "after rename.txt"])
        .unwrap();
    f.repo
        .git
        .write(&["rm", "--", "staged deletion.txt"])
        .unwrap();

    let stale = f.repo.snapshot().unwrap();
    f.file("new file.txt", "worktree contents\n");
    assert!(act(
        &f.repo,
        Action::StageAllChanges {
            files: stale.changes,
            head: stale.head,
            unstage: false,
        },
    )
    .is_err());
    assert!(f.repo.git.read(&["show", ":new file.txt"]).is_err());

    let current = f.repo.snapshot().unwrap();
    act(
        &f.repo,
        Action::StageAllChanges {
            files: current.changes,
            head: current.head,
            unstage: false,
        },
    )
    .unwrap();
    assert_eq!(
        f.repo.git.text(&["show", ":new file.txt"]).unwrap(),
        "worktree contents"
    );

    let staged = f.repo.snapshot().unwrap();
    act(
        &f.repo,
        Action::StageAllChanges {
            files: staged.changes,
            head: staged.head,
            unstage: true,
        },
    )
    .unwrap();
    assert_eq!(
        f.repo.git.text(&["ls-files"]).unwrap(),
        "before rename.txt\nstaged deletion.txt"
    );
    assert!(!f.repo.root.join("before rename.txt").exists());
    assert!(!f.repo.root.join("staged deletion.txt").exists());
    assert_eq!(
        fs::read_to_string(f.repo.root.join("after rename.txt")).unwrap(),
        "original\n"
    );
    assert_eq!(
        fs::read_to_string(f.repo.root.join("new file.txt")).unwrap(),
        "worktree contents\n"
    );
}

#[test]
fn stages_and_unstages_only_the_selected_files_on_unborn_and_existing_heads() {
    let f = Fixture::new();
    let names = ["space name.txt", "[literal].txt"];
    let stage = |staged| {
        act(
            &f.repo,
            Action::StageFiles {
                paths: names.iter().map(|name| (*name).into()).collect(),
                staged,
                directory: None,
            },
        )
        .unwrap();
    };
    for name in names {
        f.file(name, "first\n");
    }
    f.file("i.txt", "outside selection\n");
    stage(false);
    assert_eq!(
        f.repo.git.text(&["ls-files"]).unwrap(),
        "[literal].txt\nspace name.txt"
    );
    stage(true);
    assert_eq!(f.repo.git.text(&["ls-files"]).unwrap(), "");
    for name in names {
        assert!(f.repo.root.join(name).is_file());
    }
    f.commit("initial");
    for name in names {
        f.file(name, "second\n");
    }
    f.file("i.txt", "staged independently\n");
    f.repo.git.write(&["add", "--", "i.txt"]).unwrap();
    stage(false);
    stage(true);
    assert_eq!(
        f.repo
            .git
            .text(&["diff", "--cached", "--name-only"])
            .unwrap(),
        "i.txt"
    );
    assert_eq!(
        f.repo.git.text(&["diff", "--name-only"]).unwrap(),
        "[literal].txt\nspace name.txt"
    );
}

#[test]
fn planned_lines_validate_the_exact_patch_and_publish_the_index_only_on_success() {
    use gitrin_core::model::PlannedLines;
    let f = Fixture::new();
    let plan = |path: &str, text: &str| {
        let patch = f.repo.diff(&DiffSource::Working { staged: false }, path, None).unwrap();
        let line = patch.lines().position(|line| line == text).unwrap();
        PlannedLines { path: path.into(), patch, lines: vec![line] }
    };
    let commit = |planned_lines| act(&f.repo, Action::Commit {
        title: "selected lines".into(), body: String::new(), amend: false,
        include: vec!["whole".into()], expected: None, planned_lines,
    });
    f.file("a", "first\nsecond\n");
    f.file("b", "other\n");
    f.file("whole", "whole file\n");
    let a = plan("a", "+second");
    let b = plan("b", "+other");
    f.file("b", "different\n");
    assert!(commit(vec![a.clone(), b]).is_err());
    assert!(f.repo.head().is_none());
    assert!(f.repo.git.text(&["ls-files"]).unwrap().is_empty());
    assert!(!f.repo.git_dir.join("index.lock").exists());
    commit(vec![a]).unwrap();
    assert_eq!(f.repo.git.text(&["show", "HEAD:a"]).unwrap(), "second");
    assert_eq!(f.repo.git.text(&["show", "HEAD:whole"]).unwrap(), "whole file");
    assert_eq!(f.repo.git.text(&["status", "--short"]).unwrap(), " M a\n?? b");

    f.file("a", "now staged\n");
    f.repo.git.write(&["add", "a"]).unwrap();
    f.file("a", "now staged\nplanned\nexcluded\n");
    let mixed = plan("a", "+planned");
    let prior_head = f.repo.head();
    let prior_index = f.repo.git.text(&["ls-files", "--stage"]).unwrap();
    f.repo.git.write(&["config", "commit.gpgsign", "true"]).unwrap();
    f.repo.git.write(&["config", "gpg.format", "openpgp"]).unwrap();
    f.repo.git.write(&["config", "gpg.program", "nonexistent-gitrin-test-signer"]).unwrap();
    assert!(commit(vec![mixed.clone()]).is_err());
    assert_eq!(f.repo.head(), prior_head);
    assert_eq!(f.repo.git.text(&["ls-files", "--stage"]).unwrap(), prior_index);
    f.repo.git.write(&["config", "commit.gpgsign", "false"]).unwrap();
    commit(vec![mixed]).unwrap();
    assert_eq!(f.repo.git.text(&["show", "HEAD:a"]).unwrap(), "now staged\nplanned");
    assert_eq!(fs::read_to_string(f.repo.root.join("a")).unwrap(), "now staged\nplanned\nexcluded\n");
}

fn auto_plan(repo: &Repository) -> gitrin_core::model::OperationPlan {
    let (changes, version) = repo.versioned_changes().unwrap();
    gitrin_core::model::OperationPlan {
        root: repo.root.to_str().unwrap().into(), head: repo.head(), branch: repo.branch(),
        include: changes.iter().filter(|f| f.unstaged != '.').map(|f| f.path.clone()).collect(),
        changes, version, partial: vec![], ready: true, save_branch: None,
    }
}

#[test]
fn switch_saves_only_complete_current_plans() {
    use gitrin_core::model::OperationOutcome;
    let f = Fixture::new();
    f.file("a", "base\n");
    f.commit("base");
    f.repo.git.write(&["branch", "other"]).unwrap();
    f.file("a", "index\n");
    f.repo.git.write(&["add", "a"]).unwrap();
    f.file("a", "both\n");
    f.file("new", "untracked\n");
    let switch = |plan| f.repo.run_operation(Action::Move {
        selection: Selection::Branch { reference: "refs/heads/other".into() }, create_tracking: false,
    }, Some(plan), &AtomicBool::new(false)).unwrap();
    let mut excluded = auto_plan(&f.repo);
    excluded.include.retain(|path| path != "a");
    assert!(matches!(switch(excluded).outcome, OperationOutcome::Organize { paths, .. } if paths == ["a"]));
    assert_eq!(f.repo.git.text(&["show", ":a"]).unwrap(), "index");
    let stale = auto_plan(&f.repo);
    f.file("a", "later edit\n");
    assert!(matches!(switch(stale).outcome, OperationOutcome::Organize { .. }));
    let saved = switch(auto_plan(&f.repo)).saved.unwrap();
    assert_eq!(f.repo.git.text(&["rev-parse", "main"]).unwrap(), saved);
    assert_eq!(f.repo.git.text(&["show", "main:a"]).unwrap(), "later edit");
    assert_eq!(f.repo.git.text(&["show", "main:new"]).unwrap(), "untracked");
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/other"));
    assert!(f.repo.status().unwrap().is_empty());

    f.repo.git.write(&["switch", "--detach"]).unwrap();
    f.file("b", "detached\n");
    assert_eq!(switch(auto_plan(&f.repo)).outcome, OperationOutcome::NameBranch);
    assert!(f.repo.branch().is_none());
    let mut plan = auto_plan(&f.repo);
    plan.save_branch = Some("saved".into());
    let saved = switch(plan).saved.unwrap();
    assert_eq!(f.repo.git.text(&["rev-parse", "saved"]).unwrap(), saved);
    assert_eq!(f.repo.git.text(&["show", "saved:b"]).unwrap(), "detached");
}

#[test]
fn autosaved_range_revert_preserves_new_work_and_waits_on_overlap() {
    use gitrin_core::model::OperationOutcome;
    for overlap in [false, true] {
        let f = Fixture::new();
        f.file("a", "base\n");
        f.commit("base");
        f.file("a", "one\n");
        let oid = f.commit("first");
        f.file("a", "two\n");
        let head = f.commit("last");
        f.file("new", "keep\n");
        if overlap { f.file("a", "edited\n"); }
        let result = f.repo.run_operation(Action::RevertThrough { oid, expected: HistoryTarget {
            branch: "refs/heads/main".into(), head,
        } }, Some(auto_plan(&f.repo)), &AtomicBool::new(false)).unwrap();
        let saved = result.saved.unwrap();
        assert_eq!(f.repo.git.text(&["show", "HEAD:new"]).unwrap(), "keep");
        if overlap {
            assert_eq!(result.outcome, OperationOutcome::Conflicts);
            act(&f.repo, Action::Abort).unwrap();
            assert_eq!(f.repo.head(), Some(saved));
            assert_eq!(f.repo.git.text(&["show", "HEAD:a"]).unwrap(), "edited");
        } else {
            assert_eq!(result.outcome, OperationOutcome::Completed);
            assert_eq!(f.repo.git.text(&["rev-parse", "HEAD^"]).unwrap(), saved);
            assert_eq!(f.repo.git.text(&["show", "HEAD:a"]).unwrap(), "base");
        }
    }
}

#[test]
fn conflict_choices_survive_staging_reopen_and_reverse_order() {
    use gitrin_core::model::OperationOutcome;
    let f = Fixture::new();
    let content = |a, b| format!("{a}\n1\n2\n3\n4\n5\n6\n7\n8\n{b}\n");
    f.file("a", &content("base", "base"));
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    f.file("a", &content("incoming1", "incoming2"));
    f.commit("topic");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("a", &content("ours1", "ours2"));
    f.commit("main");
    let merge = Action::Merge { source: Selection::Branch { reference: "refs/heads/topic".into() }, target: "refs/heads/main".into(), mode: MergeMode::Merge };
    let result = f.repo.run_operation(merge, Some(auto_plan(&f.repo)), &AtomicBool::new(false)).unwrap();
    assert_eq!(result.outcome, OperationOutcome::Conflicts);
    let view = || f.repo.conflict_view("a").unwrap().unwrap();
    let choose = |version, block, side| act(&f.repo, Action::ChooseConflict { path: "a".into(), version, block, side });
    let stale = view().version;
    choose(stale.clone(), 1, ConflictSide::Incoming).unwrap();
    assert!(choose(stale, 0, ConflictSide::Current).is_err());
    choose(view().version, 0, ConflictSide::Both).unwrap();
    assert!(f.repo.snapshot().unwrap().resolved_conflicts.contains(&"a".to_string()));
    let reopened = Repository::open(&f.repo.root).unwrap().conflict_view("a").unwrap().unwrap();
    choose(reopened.version, 0, ConflictSide::Current).unwrap();
    assert_eq!(fs::read_to_string(f.repo.root.join("a")).unwrap(), content("ours1", "incoming2"));
    assert_eq!(f.repo.git.text(&["show", ":a"]).unwrap(), content("ours1", "incoming2").trim_end());
    let version = view().version;
    f.file("a", "externally edited\n");
    assert!(choose(version, 0, ConflictSide::Incoming).is_err());
    assert_eq!(fs::read_to_string(f.repo.root.join("a")).unwrap(), "externally edited\n");
}

#[test]
fn bulk_conflict_choices_keep_previous_resolutions_and_unrelated_changes() {
    let content = |a, b| format!("{a}\n1\n2\n3\n4\n5\n6\n7\n8\n{b}\n");
    for incoming in [true, false] {
        let f = Fixture::new();
        f.file("text", &content("base", "base"));
        f.file("binary", "base\0");
        f.commit("base");
        f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
        f.file("text", &content("incoming1", "incoming2"));
        f.file("binary", "incoming\0");
        f.commit("topic");
        f.repo.git.write(&["switch", "main"]).unwrap();
        f.file("text", &content("ours1", "ours2"));
        f.file("binary", "ours\0");
        f.commit("main");
        assert!(f.repo.git.write(&["merge", "topic"]).is_err());
        f.file("outside", "untracked\n");
        let initial = f.repo.snapshot().unwrap();
        let version = f.repo.conflict_view("text").unwrap().unwrap().version;
        let side = if incoming { ConflictSide::Current } else { ConflictSide::Incoming };
        act(&f.repo, Action::ChooseConflict { path: "text".into(), version, block: 1, side }).unwrap();
        let accept = |snapshot: gitrin_core::model::Snapshot| act(&f.repo, Action::AcceptAllConflicts {
            expected_changes: snapshot.change_version, head: snapshot.head, incoming, directory: None,
        });
        assert!(accept(initial).is_err());
        accept(f.repo.snapshot().unwrap()).unwrap();
        let expected = if incoming { content("incoming1", "ours2") } else { content("ours1", "incoming2") };
        assert_eq!(f.repo.git.read(&["show", ":text"]).unwrap(), expected.as_bytes());
        assert_eq!(f.repo.git.read(&["show", ":binary"]).unwrap(),
            if incoming { "incoming\0".as_bytes() } else { "ours\0".as_bytes() });
        let status = f.repo.status().unwrap();
        assert!(status.iter().all(|file| !file.conflict));
        assert!(status.iter().any(|file| file.path == "outside" && file.unstaged == '?'));
    }
}

#[test]
fn bulk_conflict_acceptance_uses_the_chosen_file_when_markers_are_nested() {
    let incoming_text = "<<<<<<< HEAD\nold current\n=======\nold incoming\n>>>>>>> old-topic\n";
    for incoming in [true, false] {
        let f = Fixture::new();
        f.file("file", "base\n");
        f.commit("base");
        f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
        f.file("file", incoming_text);
        f.commit("topic");
        f.repo.git.write(&["switch", "main"]).unwrap();
        f.file("file", "current\n");
        f.commit("main");
        assert!(f.repo.git.write(&["merge", "topic"]).is_err());
        let nested = "<<<<<<< HEAD\ncurrent\n=======\n<<<<<<< HEAD\nold current\n=======\nold incoming\n>>>>>>> old-topic\n>>>>>>> topic\n";
        f.file("file", nested);
        let accept = |incoming| {
            let snapshot = f.repo.snapshot().unwrap();
            act(&f.repo, Action::AcceptAllConflicts {
                expected_changes: snapshot.change_version, head: snapshot.head, incoming, directory: None,
            })
        };
        accept(incoming).unwrap();
        let expected = if incoming { incoming_text } else { "current\n" };
        assert_eq!(f.repo.git.read(&["show", ":file"]).unwrap(), expected.as_bytes());
        assert!(f.repo.status().unwrap().iter().all(|file| !file.conflict));
    }
}

#[test]
fn other_worktree_keeps_its_own_commit_plan() {
    use gitrin_core::model::OperationOutcome;
    let f = Fixture::new();
    f.file("a", "base\n");
    f.commit("base");
    let other = f.link("other");
    put(&other.root, "a", "other\n");
    f.file("new", "ours\n");
    let plan = auto_plan(&f.repo);
    let head = f.repo.head();
    let target = "refs/heads/other".to_string();
    let merge = Action::Merge { source: Selection::Branch { reference: "refs/heads/main".into() }, target: target.clone(), mode: MergeMode::Merge };
    let result = f.repo.run_operation(merge, Some(plan.clone()), &AtomicBool::new(false)).unwrap();
    assert!(matches!(result.outcome, OperationOutcome::Organize { target: Some(path), .. } if Path::new(&path) == other.root));
    let result = f.repo.run_operation(Action::Move { selection: Selection::Branch { reference: target }, create_tracking: false },
        Some(plan), &AtomicBool::new(false)).unwrap();
    assert_eq!(result.worktree.as_deref(), other.root.to_str());
    assert!(result.saved.is_none());
    assert_eq!(f.repo.head(), head);
    assert_eq!(other.head(), head);
}

#[test]
fn pull_rebases_private_linear_history_and_merges_published_history() {
    use gitrin_core::model::OperationOutcome;
    for (autosave, overlap, published, local_merge, transient_overlap) in [
        (true, true, false, false, false), (true, false, false, false, false),
        (false, false, true, false, false), (false, false, false, true, false),
        (false, false, false, false, true),
    ] {
        let f = Fixture::new();
        f.file("a", "base\n");
        f.commit("base");
        let clone = gitrin_core::clone(f.repo.root.to_str().unwrap(), &f.temp.path().join("clone"), &AtomicBool::new(false)).unwrap();
        clone.git.write(&["config", "user.name", "Test"]).unwrap();
        clone.git.write(&["config", "user.email", "test@example.invalid"]).unwrap();
        clone.git.write(&["config", "pull.ff", "only"]).unwrap();
        f.file("a", "remote\n");
        let remote = f.commit("remote");
        if local_merge {
            clone.git.write(&["switch", "-c", "side"]).unwrap();
            put(&clone.root, "side", "side branch\n");
            clone.git.write(&["add", "side"]).unwrap();
            clone.git.write(&["commit", "-m", "side"]).unwrap();
            clone.git.write(&["switch", "main"]).unwrap();
            clone.git.write(&["merge", "--no-ff", "--no-edit", "side"]).unwrap();
        }
        if transient_overlap {
            put(&clone.root, "a", "intermediate local edit\n");
            clone.git.write(&["commit", "-am", "intermediate"]).unwrap();
            put(&clone.root, "a", "base\n");
        }
        put(&clone.root, if overlap { "a" } else { "local" }, "mine\n");
        if !autosave {
            clone.git.write(&["add", "-A"]).unwrap();
            clone.git.write(&["commit", "-m", "local"]).unwrap();
        }
        let before = clone.head().unwrap();
        if published {
            clone.git.write(&["update-ref", "refs/remotes/origin/main", &before]).unwrap();
        }
        let result = clone.run_operation(Action::Pull { remote: "origin".into(), reference: "refs/heads/main".into() },
            Some(auto_plan(&clone)), &AtomicBool::new(false)).unwrap();
        assert_eq!(result.saved.is_some(), autosave);
        if overlap {
            assert_eq!(result.outcome, OperationOutcome::Conflicts);
            assert_eq!(clone.operation(), Some("merge"));
            assert_eq!(clone.head(), result.saved);
            assert_eq!(clone.snapshot().unwrap().merge_heads, [remote]);
        } else {
            assert_eq!(result.outcome, OperationOutcome::Completed);
            let tip = clone.commit(&clone.head().unwrap()).unwrap();
            if published || local_merge || transient_overlap {
                assert_eq!(tip.parents, [before, remote]);
            } else {
                assert_eq!(tip.parents, [remote]);
                assert_ne!(tip.oid, result.saved.unwrap());
            }
            assert_eq!(clone.git.text(&["show", "HEAD:local"]).unwrap(), "mine");
            if transient_overlap {
                assert_eq!(clone.git.text(&["show", "HEAD:a"]).unwrap(), "remote");
                assert_eq!(result.notice.as_deref(), Some("リベースで競合したためマージで取り込みました"));
            }
        }
    }
}

#[test]
fn auto_commit_rejects_excluded_lines_even_with_a_matching_patch() {
    use gitrin_core::model::{OperationOutcome, PlannedLines};
    let f = Fixture::new();
    f.file("a", "base\n");
    let head = f.commit("base");
    f.repo.git.write(&["branch", "other"]).unwrap();
    f.file("a", "base\nfirst\nsecond\n");
    let patch = f.repo.diff(&DiffSource::Working { staged: false }, "a", None).unwrap();
    let additions = patch.lines().enumerate().filter(|(_, line)| line.starts_with('+') && !line.starts_with("+++"))
        .map(|(index, _)| index).collect::<Vec<_>>();
    let switch = |lines: Vec<usize>| {
        let mut plan = auto_plan(&f.repo);
        plan.include.clear();
        plan.partial.push(PlannedLines { path: "a".into(), patch: patch.clone(), lines });
        f.repo.run_operation(Action::Move {
            selection: Selection::Branch { reference: "refs/heads/other".into() }, create_tracking: false,
        }, Some(plan), &AtomicBool::new(false)).unwrap()
    };
    assert!(matches!(switch(vec![additions[0]]).outcome, OperationOutcome::Organize { paths, .. } if paths == ["a"]));
    assert_eq!(f.repo.head().unwrap(), head);
    assert!(f.repo.git.text(&["diff", "--cached"]).unwrap().is_empty());
    assert!(switch(additions).saved.is_some());
    assert_eq!(f.repo.git.text(&["show", "main:a"]).unwrap(), "base\nfirst\nsecond");
}

#[test]
fn binary_adoption_and_modify_delete_stage_the_chosen_file() {
    let f = Fixture::new();
    f.file("document", "base\n");
    f.file("binary", "a\0base");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    fs::remove_file(f.repo.root.join("document")).unwrap();
    f.file("binary", "a\0topic");
    f.commit("topic");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("document", "local\n");
    f.file("binary", "a\0local");
    f.commit("main");
    let result = f.repo.run_operation(Action::Merge { source: Selection::Branch { reference: "refs/heads/topic".into() },
        target: "refs/heads/main".into(), mode: MergeMode::Merge }, Some(auto_plan(&f.repo)), &AtomicBool::new(false)).unwrap();
    assert_eq!(result.outcome, gitrin_core::model::OperationOutcome::Conflicts);
    f.file("binary", "a\0manual");
    let binary = f.repo.status().unwrap().into_iter().find(|file| file.path == "binary").unwrap();
    assert!(act(&f.repo, Action::ConflictFile {
        expected_changes: None, file: binary, head: f.repo.head(), action: ConflictFileAction::Recreate,
    }).is_err());
    assert_eq!(fs::read(f.repo.root.join("binary")).unwrap(), b"a\0manual");
    for path in ["binary", "document"] {
        assert!(f.repo.conflict_view(path).is_err());
        let file = f.repo.status().unwrap().into_iter().find(|f| f.path == path).unwrap();
        act(&f.repo, Action::ConflictFile { expected_changes: None, file, head: f.repo.head(), action: ConflictFileAction::AcceptIncoming }).unwrap();
    }
    assert!(!f.repo.root.join("document").exists());
    assert_eq!(f.repo.git.read(&["show", ":binary"]).unwrap(), b"a\0topic");
    assert!(f.repo.status().unwrap().iter().all(|f| !f.conflict));
}

#[cfg(unix)]
#[test]
fn failed_autosave_hook_and_failed_operation_keep_their_respective_states() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.file("a", "base\n");
    let head = f.commit("base");
    f.file("a", "staged\n");
    f.repo.git.write(&["add", "a"]).unwrap();
    f.file("a", "planned\n");
    let hook = f.repo.git_dir.join("hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    f.repo.git.write(&["remote", "add", "gone", f.temp.path().join("missing-remote").to_str().unwrap()]).unwrap();
    let pull = || f.repo.run_operation(Action::Pull { remote: "gone".into(), reference: "refs/heads/main".into() },
        Some(auto_plan(&f.repo)), &AtomicBool::new(false));
    assert!(pull().is_err());
    assert_eq!(f.repo.head().unwrap(), head);
    assert_eq!(f.repo.git.text(&["show", ":a"]).unwrap(), "staged");
    fs::remove_file(hook).unwrap();
    let error = pull().unwrap_err();
    let saved = f.repo.head().unwrap();
    assert_ne!(saved, head);
    assert!(error.contains(&saved));
    assert_eq!(f.repo.git.text(&["show", "HEAD:a"]).unwrap(), "planned");
}

#[test]
fn conflict_confirmation_revalidates_manual_edits_and_file_choices() {
    let f = Fixture::new();
    f.file("a", "base\n");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "incoming"]).unwrap();
    f.file("a", "theirs\n");
    f.commit("incoming");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("a", "ours\n");
    let head = f.commit("main");
    assert!(f.repo.git.write(&["merge", "incoming"]).is_err());
    let original = f.repo.conflict_text("a").unwrap();
    let confirm = |version: String| act(&f.repo, Action::MarkResolved {
        path: "a".into(), expected_version: Some(version),
    });
    let original_view = f.repo.conflict_view("a").unwrap().unwrap();
    assert!(confirm(original_view.version).is_err());
    f.file("a", "manual resolution\n");
    let manual = f.repo.conflict_view("a").unwrap().unwrap().version;
    let (files, version) = f.repo.versioned_changes().unwrap();
    f.file("a", &original);
    assert!(confirm(manual).is_err());
    assert!(act(&f.repo, Action::ConflictFile {
        file: files[0].clone(), head: Some(head.clone()), action: ConflictFileAction::AcceptIncoming,
        expected_changes: Some(version.clone()),
    }).is_err());
    assert!(act(&f.repo, Action::ConflictFile {
        file: files[0].clone(), head: Some(head), action: ConflictFileAction::ResolveCurrentContents,
        expected_changes: Some(version),
    }).is_err());
    assert!(!f.repo.git.read(&["ls-files", "--unmerged", "--", "a"]).unwrap().is_empty());
    assert_eq!(f.repo.conflict_text("a").unwrap(), original);
    f.file("a", "final edits\n");
    confirm(f.repo.conflict_view("a").unwrap().unwrap().version).unwrap();
    assert_eq!(f.repo.git.text(&["show", ":a"]).unwrap(), "final edits");
    let reviewed = f.repo.versioned_changes().unwrap().1;
    f.file("a", "edited again after opening confirmation\n");
    let outcome = f.repo.run_operation(Action::Continue { expected_changes: Some(reviewed) },
        None, &AtomicBool::new(false)).unwrap().outcome;
    assert!(matches!(outcome, gitrin_core::model::OperationOutcome::Organize { .. }));
    assert_eq!(f.repo.operation(), Some("merge"));

}

#[test]
fn failed_skip_is_reported_and_an_empty_resolution_can_be_finished() {
    use gitrin_core::model::OperationOutcome;
    let f = Fixture::new();
    f.file("a", "base\n");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "incoming"]).unwrap();
    f.file("a", "theirs\n");
    let incoming = f.commit("incoming");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("a", "ours\n");
    let original_head = f.commit("main");
    assert!(f.repo.git.write(&["cherry-pick", &incoming]).is_err());
    let run = |action| f.repo.run_operation(action, None, &AtomicBool::new(false));
    let skip = || Action::Skip { expected_changes: None, operation: "cherry-pick".into() };
    let lock = f.repo.git_dir.join("index.lock");
    fs::write(&lock, "").unwrap();
    assert!(run(skip()).is_err());
    fs::remove_file(lock).unwrap();
    let file = f.repo.status().unwrap().pop().unwrap();
    act(&f.repo, Action::ConflictFile {
        file, head: Some(original_head.clone()), action: ConflictFileAction::AcceptCurrent, expected_changes: None,
    }).unwrap();
    assert!(matches!(run(Action::Continue { expected_changes: None }).unwrap().outcome, OperationOutcome::Organize { .. }));
    let version = f.repo.versioned_changes().unwrap().1;
    f.file("new", "new staged edit");
    f.repo.git.write(&["add", "new"]).unwrap();
    let empty_skip = |expected| Action::Skip { operation: "cherry-pick".into(), expected_changes: Some(expected) };
    assert!(run(empty_skip(version)).is_err());
    assert_eq!(f.repo.git.text(&["show", ":new"]).unwrap(), "new staged edit");
    f.repo.git.write(&["restore", "--staged", "--", "new"]).unwrap();
    assert_eq!(run(empty_skip(f.repo.versioned_changes().unwrap().1)).unwrap().outcome, OperationOutcome::Completed);
    assert!(f.repo.operation().is_none());
    assert_eq!(f.repo.head(), Some(original_head));
}

#[test]
fn autosaved_range_revert_keeps_ignored_files_before_saving() {
    for (restored, ignored, pattern) in [
        ("local", "local", "local"),
        ("local", "local/secret", "local/secret"),
        ("local/tracked", "local", "local"),
        ("local", "LOCAL", "local"),
    ] {
        let f = Fixture::new();
        if ignored == "LOCAL" && f.repo.git.text(&["config", "--bool", "--get", "core.ignorecase"]).as_deref() != Ok("true") {
            continue;
        }
        let tracked = f.repo.root.join(restored);
        fs::create_dir_all(tracked.parent().unwrap()).unwrap();
        f.file(restored, "version in history\n");
        f.commit("base");
        f.repo.git.write(&["rm", "--", restored]).unwrap();
        f.file(".gitignore", &format!("{pattern}\n"));
        let oid = f.commit("ignore local data");
        f.file("notes", "range tip\n");
        let head = f.commit("notes");
        let private = f.repo.root.join(ignored);
        fs::create_dir_all(private.parent().unwrap()).unwrap();
        f.file(ignored, "private data\n");
        f.file("pending", "saved work\n");

        let err = f.repo.run_operation(
            Action::RevertThrough { oid, expected: HistoryTarget { branch: "refs/heads/main".into(), head: head.clone() } },
            Some(auto_plan(&f.repo)), &AtomicBool::new(false),
        ).unwrap_err();
        assert!(err.contains("無視対象"), "{err}");
        assert_eq!(f.repo.head(), Some(head));
        assert_eq!(fs::read_to_string(private).unwrap(), "private data\n");
        assert!(f.repo.git.text(&["diff", "--cached"]).unwrap().is_empty());
    }
}

#[cfg(unix)]
#[test]
fn range_revert_keeps_ignored_files_created_by_an_autosave_hook() {
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new();
    f.file("local", "tracked before the selected commit\n");
    f.commit("track local");
    f.repo.git.write(&["rm", "local"]).unwrap();
    f.file(".gitignore", "local\n");
    let start = f.commit("ignore local");
    f.file("notes", "range tip\n");
    let original_head = f.commit("add notes");
    f.file("pending", "changes to save\n");
    let hook = f.repo.git_dir.join("hooks/post-commit");
    fs::write(&hook, "#!/bin/sh\nprintf 'private data\\n' > local\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

    let error = act_with_plan(
        &f.repo,
        Action::RevertThrough {
            oid: start,
            expected: HistoryTarget {
                branch: "refs/heads/main".into(),
                head: original_head.clone(),
            },
        },
    )
    .unwrap_err();
    let saved = f.repo.head().unwrap();
    assert_ne!(saved, original_head);
    assert!(error.contains(&saved), "{error}");
    assert!(error.contains("無視対象"), "{error}");
    assert_eq!(f.repo.git.text(&["show", "HEAD:pending"]).unwrap(), "changes to save");
    assert_eq!(fs::read_to_string(f.repo.root.join("local")).unwrap(), "private data\n");
    assert!(f.repo.operation().is_none());
}

#[test]
fn detached_autosave_gets_a_branch_before_merge_switches_to_its_target() {
    use gitrin_core::model::OperationOutcome;
    let f = Fixture::new();
    f.file("notes", "base\n");
    let base = f.commit("base");
    f.repo.git.write(&["branch", "target"]).unwrap();
    f.file("source", "incoming\n");
    let source = f.commit("incoming");
    f.repo.git.write(&["switch", "--detach", &base]).unwrap();
    f.file("pending", "work to keep\n");
    let merge = |plan| f.repo.run_operation(
        Action::Merge { source: Selection::Commit { oid: source.clone() }, target: "refs/heads/target".into(), mode: MergeMode::Merge },
        Some(plan), &AtomicBool::new(false),
    ).unwrap();

    assert_eq!(merge(auto_plan(&f.repo)).outcome, OperationOutcome::NameBranch);
    assert_eq!(f.repo.head(), Some(base));
    assert!(f.repo.branch().is_none());
    let mut plan = auto_plan(&f.repo);
    plan.save_branch = Some("saved-work".into());
    let saved = merge(plan).saved.unwrap();
    assert_eq!(f.repo.git.text(&["rev-parse", "saved-work"]).unwrap(), saved);
    assert_eq!(f.repo.git.text(&["show", "saved-work:pending"]).unwrap(), "work to keep");
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/target"));
    assert_eq!(f.repo.head(), Some(source));
}

#[cfg(unix)]
#[test]
fn rejected_detached_save_leaves_head_index_and_branches_untouched() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    f.file("a", "base\n");
    let head = f.commit("base");
    f.repo.git.write(&["switch", "--detach"]).unwrap();
    f.file("a", "staged\n");
    f.repo.git.write(&["add", "a"]).unwrap();
    f.file("a", "uncommitted\n");
    let hook = f.repo.git_dir.join("hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();

    let mut plan = auto_plan(&f.repo);
    plan.save_branch = Some("rescue".into());
    let r = f.repo.run_operation(
        Action::Move { selection: Selection::Branch { reference: "refs/heads/main".into() }, create_tracking: false },
        Some(plan), &AtomicBool::new(false),
    );
    assert!(r.is_err());
    assert_eq!(f.repo.head(), Some(head));
    assert!(f.repo.branch().is_none());
    assert!(f.repo.find_branch("refs/heads/rescue").is_err());
    assert_eq!(f.repo.git.text(&["show", ":a"]).unwrap(), "staged");
    assert_eq!(fs::read_to_string(f.repo.root.join("a")).unwrap(), "uncommitted\n");
}

fn commit_new_branch(f: &Fixture, name: &str, include: &[&str]) -> gitrin_core::git::Result<gitrin_core::model::ActionResult> {
    act(&f.repo, Action::CommitNewBranch {
        name: name.into(),
        head: f.repo.head(),
        branch: f.repo.branch(),
        version: f.repo.versioned_changes()?.1,
        title: "selected edits".into(),
        body: String::new(),
        include: include.iter().map(|s| s.to_string()).collect(),
        planned_lines: vec![],
    })
}

#[test]
fn new_branch_commit_stays_on_original_head_until_move_is_requested() {
    let f = Fixture::new();
    f.file("a", "base\n");
    let base = f.commit("base");
    f.file("a", "selected\n");
    f.file("b", "remaining\n");
    assert!(commit_new_branch(&f, "first", &["a"]).unwrap().notice.is_some());
    assert_eq!(f.repo.head().unwrap(), base);
    assert_eq!(f.repo.git.text(&["show", "first:a"]).unwrap(), "selected");
    assert_eq!(f.repo.git.text(&["status", "--short"]).unwrap(), "?? b");
    assert!(commit_new_branch(&f, "second", &["b"]).unwrap().notice.is_none());
    assert_eq!(f.repo.head().as_deref(), Some(base.as_str()));
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/main"));
    assert!(f.repo.status().unwrap().is_empty());
    let move_action = Action::MoveAfterBranchCommit {
        name: "second".into(), head: f.repo.head(), branch: f.repo.branch(),
    };
    f.file("late", "new edit\n");
    assert!(act(&f.repo, move_action.clone()).is_err());
    assert_eq!(f.repo.head().as_deref(), Some(base.as_str()));
    assert_eq!(fs::read_to_string(f.repo.root.join("late")).unwrap(), "new edit\n");
    fs::remove_file(f.repo.root.join("late")).unwrap();
    act(&f.repo, move_action).unwrap();
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/second"));
    assert_eq!(f.repo.git.text(&["rev-parse", "HEAD^"]).unwrap(), base);
    assert!(f.repo.status().unwrap().is_empty());
}

#[test]
fn new_branch_commit_preserves_unstaged_lines_on_detached_head() {
    let f = Fixture::new();
    let base = "one\n2\n3\n4\n5\n6\n7\n8\nnine\n";
    f.file("file", base);
    let head = f.commit("base");
    f.repo.git.write(&["switch", "--detach"]).unwrap();
    let staged = base.replace("one", "ONE");
    f.file("file", &staged);
    f.repo.git.write(&["add", "file"]).unwrap();
    f.file("file", &staged.replace("nine", "NINE"));
    assert!(commit_new_branch(&f, "partial", &[]).unwrap().notice.is_some());
    assert_eq!(f.repo.branch(), None);
    assert_eq!(f.repo.head().unwrap(), head);
    assert_eq!(f.repo.git.text(&["show", "partial:file"]).unwrap(), staged.trim_end());
    assert_eq!(fs::read_to_string(f.repo.root.join("file")).unwrap(), base.replace("nine", "NINE"));
    assert!(f.repo.git.read(&["diff", "--cached", "--quiet"]).is_ok());
}

#[test]
fn new_branch_commit_splits_adjacent_planned_lines_in_a_new_file() {
    let f = Fixture::new();
    f.file("notes", "selected\nremaining\n");
    let patch = f.repo.diff(&DiffSource::Working { staged: false }, "notes", None).unwrap();
    let line = patch.lines().position(|l| l == "+selected").unwrap();
    let action = Action::CommitNewBranch {
        name: "draft".into(), head: None, branch: f.repo.branch(),
        version: f.repo.versioned_changes().unwrap().1,
        title: "one line".into(), body: String::new(), include: vec![],
        planned_lines: vec![gitrin_core::model::PlannedLines { path: "notes".into(), patch, lines: vec![line] }],
    };
    assert!(act(&f.repo, action).unwrap().notice.is_some());
    assert!(f.repo.head().is_none());
    assert_eq!(f.repo.git.text(&["show", "draft:notes"]).unwrap(), "selected");
    assert_eq!(fs::read_to_string(f.repo.root.join("notes")).unwrap(), "remaining\n");
    assert_eq!(f.repo.git.text(&["status", "--short"]).unwrap(), "?? notes");
}

#[test]
fn new_branch_commit_preserves_index_and_worktree_when_remaining_edits_conflict() {
    let f = Fixture::new();
    f.file("file", "original\n");
    let head = f.commit("base");
    f.file("file", "selected\n");
    f.repo.git.write(&["add", "file"]).unwrap();
    f.file("file", "dependent edit\n");
    assert!(commit_new_branch(&f, "draft", &[]).is_err());
    assert_eq!(f.repo.head().unwrap(), head);
    assert_eq!(f.repo.branch().as_deref(), Some("refs/heads/main"));
    assert!(f.repo.git.read(&["show-ref", "--verify", "refs/heads/draft"]).is_err());
    assert_eq!(f.repo.git.text(&["show", ":file"]).unwrap(), "selected");
    assert_eq!(fs::read_to_string(f.repo.root.join("file")).unwrap(), "dependent edit\n");
}

fn add_test_submodule(parent: &Fixture, child: &Fixture, path: &str) -> Repository {
    parent.repo.git.write(&[
        "-c", "protocol.file.allow=always", "submodule", "add", "--",
        child.repo.root.to_str().unwrap(), path,
    ]).unwrap();
    parent.repo.submodule_checkout(path).unwrap()
}

#[test]
fn submodule_family_expands_the_current_branch_and_lists_uninitialized_siblings() {
    let leaf = Fixture::new();
    leaf.file("file", "leaf");
    leaf.commit("Leaf");
    let middle = Fixture::new();
    add_test_submodule(&middle, &leaf, "inner");
    middle.commit("Add inner");
    let parent = Fixture::new();
    add_test_submodule(&parent, &middle, "lib A");
    add_test_submodule(&parent, &leaf, "lib B");
    parent.commit("Add children");
    parent.repo.git.write(&["submodule", "deinit", "--", "lib B"]).unwrap();
    parent.repo.git.write(&["-c", "protocol.file.allow=always", "submodule", "update",
        "--init", "--recursive", "--", "lib A"]).unwrap();
    let child = parent.repo.submodule_checkout("lib A").unwrap();
    let grandchild = child.submodule_checkout("inner").unwrap();

    let root_family = parent.repo.submodule_family().unwrap();
    assert_eq!(root_family.entries.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(), ["lib A", "lib B"]);
    assert!(root_family.entries[1].head.is_none());
    assert!(root_family.entries[1].indexed.is_some());
    let child_family = grandchild.submodule_family().unwrap();
    assert_eq!(Path::new(&child_family.root), parent.repo.root);
    assert_eq!(child_family.entries.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(), ["lib A", "inner", "lib B"]);
    assert_eq!(Path::new(&child_family.entries[1].owner), child.root);

    parent.repo.run_submodule_action(gitrin_core::submodules::SubmoduleAction::Initialize {
        module: root_family.entries[1].clone(),
    }, &AtomicBool::new(false)).unwrap();
    assert!(parent.repo.submodule("lib B").unwrap().head.is_some());
}

#[test]
fn submodule_move_preserves_child_edits_then_uses_the_branch_switch_autosave() {
    use gitrin_core::submodules::SubmoduleAction;

    let source = Fixture::new();
    source.file("file", "old");
    let old = source.commit("Old");
    source.file("file", "new");
    let new = source.commit("New");
    let parent = Fixture::new();
    let child = add_test_submodule(&parent, &source, "lib");
    child.git.write(&["config", "user.name", "Test Author"]).unwrap();
    child.git.write(&["config", "user.email", "test@example.invalid"]).unwrap();
    child.git.write(&["config", "commit.gpgsign", "false"]).unwrap();
    let before = parent.commit("Use newer child");
    parent.repo.git.write(&["switch", "-c", "older"]).unwrap();
    parent.repo.git.write(&["update-index", "--cacheinfo", &format!("160000,{old},lib")]).unwrap();
    parent.repo.git.write(&["commit", "-m", "Use older child"]).unwrap();
    parent.repo.git.write(&["switch", "main"]).unwrap();
    parent.repo.git.write(&["config", "submodule.recurse", "true"]).unwrap();
    put(&child.root, "untracked", "preserve me");

    let moved = act_with_plan(&parent.repo, Action::Move {
        selection: Selection::Branch { reference: "refs/heads/older".into() },
        create_tracking: false,
    }).unwrap();
    assert_eq!(moved.outcome, OperationOutcome::Completed);
    assert!(moved.saved.is_none());
    assert_eq!(child.head().as_deref(), Some(new.as_str()));
    let updates = parent.repo.submodule_updates(&before).unwrap();
    assert_eq!(updates.len(), 1);
    assert!(updates[0].module.dirty);
    let mut excluded = updates[0].plan.clone();
    excluded.include.clear();
    let refused = parent.repo.run_submodule_action(SubmoduleAction::Align {
        module: updates[0].module.clone(), plan: excluded,
    }, &AtomicBool::new(false)).unwrap();
    assert!(matches!(refused.outcome, OperationOutcome::Organize { .. }));
    assert_eq!(child.head().as_deref(), Some(new.as_str()));
    assert_eq!(fs::read_to_string(child.root.join("untracked")).unwrap(), "preserve me");
    let saved = parent.repo.run_submodule_action(SubmoduleAction::Align {
        module: updates[0].module.clone(), plan: updates[0].plan.clone(),
    }, &AtomicBool::new(false)).unwrap().saved.unwrap();
    assert_eq!(child.head().as_deref(), Some(old.as_str()));
    assert_eq!(child.git.text(&["rev-parse", "refs/heads/main"]).unwrap(), saved);
    assert_eq!(child.git.text(&["show", "refs/heads/main:untracked"]).unwrap(), "preserve me");
    assert_eq!(parent.repo.git.text(&["rev-parse", ":lib"]).unwrap(), old);
}

#[test]
fn submodule_comparison_resolution_and_removal_preserve_child_work() {
    use gitrin_core::submodules::SubmoduleAction;

    let source = Fixture::new();
    source.file("file", "old");
    let old = source.commit("Old");
    source.file("file", "new");
    let new = source.commit("New");
    let parent = Fixture::new();
    let child = add_test_submodule(&parent, &source, "lib");
    parent.commit("Add child");
    child.git.write(&["switch", "--detach", &old]).unwrap();
    let commits = parent.repo.submodule_comparison("lib").unwrap();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].oid, new);
    assert!(!commits[0].added);
    let entries = format!("0 {new}\tlib\n160000 {old} 2\tlib\n160000 {new} 3\tlib\n");
    parent.repo.git.input(&["update-index", "--index-info"], entries.as_bytes()).unwrap();
    put(&child.root, "local", "keep");
    let module = parent.repo.submodule("lib").unwrap();
    assert_eq!(module.current_side.as_deref(), Some(old.as_str()));
    assert_eq!(module.incoming_side.as_deref(), Some(new.as_str()));
    parent.repo.run_submodule_action(SubmoduleAction::UseCheckout { module }, &AtomicBool::new(false)).unwrap();
    assert_eq!(parent.repo.git.text(&["rev-parse", ":lib"]).unwrap(), old);
    let module = parent.repo.submodule("lib").unwrap();
    assert!(parent.repo.run_submodule_action(SubmoduleAction::Deinitialize { module }, &AtomicBool::new(false)).is_err());
    assert_eq!(fs::read_to_string(child.root.join("local")).unwrap(), "keep");
}

#[test]
fn nested_submodule_push_plan_runs_descendants_first_and_retries_remaining_pushes() {
    let leaf = Fixture::new();
    leaf.file("file", "base");
    let leaf_base = leaf.commit("Leaf");
    let middle = Fixture::new();
    add_test_submodule(&middle, &leaf, "inner");
    let middle_base = middle.commit("Middle");
    let parent = Fixture::new();
    let child = add_test_submodule(&parent, &middle, "lib");
    let parent_base = parent.commit("Parent");
    parent.repo.git.write(&["-c", "protocol.file.allow=always", "submodule", "update",
        "--init", "--recursive", "--", "lib"]).unwrap();
    let grandchild = child.submodule_checkout("inner").unwrap();
    for repo in [&child, &grandchild] {
        repo.git.write(&["config", "user.name", "Test Author"]).unwrap();
        repo.git.write(&["config", "user.email", "test@example.invalid"]).unwrap();
        repo.git.write(&["config", "commit.gpgsign", "false"]).unwrap();
    }
    grandchild.git.write(&["switch", "main"]).unwrap();
    put(&grandchild.root, "file", "new leaf");
    grandchild.git.write(&["commit", "-am", "Update leaf"]).unwrap();
    let leaf_head = grandchild.head().unwrap();
    child.git.write(&["add", "--", "inner"]).unwrap();
    child.git.write(&["commit", "-m", "Update middle"]).unwrap();
    let child_head = child.head().unwrap();
    child.git.write(&["branch", "--track", "also-tracks-main-locally", "main"]).unwrap();
    let parent_head = parent.commit("Update parent");

    let publish = parent.temp.path().join("remote.git");
    parent.repo.git.write(&["clone", "--bare", parent.repo.root.to_str().unwrap(), publish.to_str().unwrap()]).unwrap();
    let bare = Git::new(&publish);
    bare.write(&["update-ref", "refs/heads/main", &parent_base]).unwrap();
    parent.repo.git.write(&["remote", "add", "origin", publish.to_str().unwrap()]).unwrap();
    parent.repo.git.write(&["fetch", "origin"]).unwrap();

    // Fetches and dry-runs can still run. The middle repository rejects writes after the leaf is sent.
    middle.repo.git.write(&["config", "receive.denyCurrentBranch", "true"]).unwrap();
    leaf.repo.git.write(&["config", "receive.denyCurrentBranch", "updateInstead"]).unwrap();
    let cancel = AtomicBool::new(false);
    // A working-tree deletion does not change the metadata in the commits being sent.
    fs::remove_file(parent.repo.root.join(".gitmodules")).unwrap();
    let approved = parent.repo.plan_submodule_push("origin", "refs/heads/main", &cancel).unwrap().unwrap();
    assert_eq!(approved.entries.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(), ["lib/inner", "lib"]);
    assert_eq!(approved.entries[0].commit, leaf_head);
    assert_eq!(approved.entries[1].commit, child_head);
    let attempt = |plan| act(&parent.repo, Action::Push { remote: "origin".into(),
        reference: "refs/heads/main".into(), publish: false, submodule_plan: Some(plan) });
    let unapproved = act(&parent.repo, Action::Push { remote: "origin".into(),
        reference: "refs/heads/main".into(), publish: false, submodule_plan: None });
    assert!(unapproved.unwrap_err().contains("not be found on any remote"));
    assert_eq!(bare.text(&["rev-parse", "refs/heads/main"]).unwrap(), parent_base);
    assert!(attempt(approved.clone()).unwrap_err().contains("サブモジュール lib の Push"));
    assert_ne!(leaf.repo.head().unwrap(), leaf_base);
    assert_eq!(middle.repo.head().unwrap(), middle_base);
    assert_eq!(bare.text(&["rev-parse", "refs/heads/main"]).unwrap(), parent_base);
    middle.repo.git.write(&["config", "receive.denyCurrentBranch", "ignore"]).unwrap();
    attempt(approved).unwrap();
    assert_eq!(middle.repo.head().unwrap(), child_head);
    assert_eq!(bare.text(&["rev-parse", "refs/heads/main"]).unwrap(), parent_head);
}

#[test]
fn submodule_pull_offers_the_new_commit_even_with_dirty_child_and_recursive_git_config() {
    let source = Fixture::new();
    source.file("file", "old");
    let old = source.commit("Old");
    source.file("file", "new");
    let new = source.commit("New");
    let parent = Fixture::new();
    let child = add_test_submodule(&parent, &source, "lib");
    child.git.write(&["switch", "--detach", &old]).unwrap();
    let before = parent.commit("Use old child");
    let remote = parent.temp.path().join("remote.git");
    parent.repo.git.write(&["clone", "--bare", parent.repo.root.to_str().unwrap(), remote.to_str().unwrap()]).unwrap();
    parent.repo.git.write(&["switch", "-c", "replacement"]).unwrap();
    parent.repo.git.write(&["update-index", "--cacheinfo", &format!("160000,{new},lib")]).unwrap();
    parent.repo.git.write(&["commit", "-m", "Use new child"]).unwrap();
    parent.repo.git.write(&["push", remote.to_str().unwrap(), "replacement:main"]).unwrap();
    parent.repo.git.write(&["switch", "main"]).unwrap();
    parent.repo.git.write(&["remote", "add", "origin", remote.to_str().unwrap()]).unwrap();
    parent.repo.git.write(&["config", "submodule.recurse", "true"]).unwrap();
    put(&child.root, "file", "in progress");

    let pull = act_with_plan(&parent.repo, Action::Pull {
        remote: "origin".into(), reference: "refs/heads/main".into(),
    }).unwrap();
    assert_eq!(pull.outcome, OperationOutcome::Completed);
    assert!(pull.saved.is_none());
    assert_eq!(child.head().as_deref(), Some(old.as_str()));
    assert_eq!(fs::read_to_string(child.root.join("file")).unwrap(), "in progress");
    let updates = parent.repo.submodule_updates(&before).unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].module.indexed.as_deref(), Some(new.as_str()));
    assert!(updates[0].module.dirty);
}

#[test]
fn submodule_alignment_cannot_overwrite_an_ignored_file() {
    use gitrin_core::submodules::SubmoduleAction;

    let source = Fixture::new();
    source.file(".gitignore", "/private\n");
    let old = source.commit("Ignore private file");
    source.file("private", "versioned file");
    source.repo.git.write(&["add", "-f", "private"]).unwrap();
    let new = source.commit("Track private file");
    let parent = Fixture::new();
    let child = add_test_submodule(&parent, &source, "lib");
    parent.commit("Use new child");
    child.git.write(&["switch", "--detach", &old]).unwrap();
    put(&child.root, "private", "local ignored contents");

    let module = parent.repo.submodule("lib").unwrap();
    assert_eq!(module.indexed.as_deref(), Some(new.as_str()));
    let plan = child.default_checkout_plan().unwrap();
    assert!(plan.changes.is_empty());
    assert!(parent.repo.run_submodule_action(SubmoduleAction::Align { module, plan }, &AtomicBool::new(false)).is_err());
    assert_eq!(child.head().as_deref(), Some(old.as_str()));
    assert_eq!(fs::read_to_string(child.root.join("private")).unwrap(), "local ignored contents");
}

#[test]
fn submodule_alignment_gives_an_unpublished_detached_commit_a_branch() {
    use gitrin_core::submodules::SubmoduleAction;

    let source = Fixture::new();
    source.file("file", "base");
    let base = source.commit("base");
    let parent = Fixture::new();
    let child = add_test_submodule(&parent, &source, "lib");
    parent.commit("Use base");
    child.git.write(&["switch", "--detach", &base]).unwrap();
    child.git.write(&["-c", "user.name=Test Author", "-c", "user.email=test@example.invalid",
        "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-m", "Unpublished"]).unwrap();
    let unpublished = child.head().unwrap();
    let module = parent.repo.submodule("lib").unwrap();
    let mut plan = child.default_checkout_plan().unwrap();
    assert!(plan.changes.is_empty());

    let cancel = AtomicBool::new(false);
    let prompted = parent.repo.run_submodule_action(
        SubmoduleAction::Align { module: module.clone(), plan: plan.clone() }, &cancel,
    ).unwrap();
    assert_eq!(prompted.outcome, OperationOutcome::NameBranch);
    assert_eq!(child.head().as_deref(), Some(unpublished.as_str()));

    plan.save_branch = Some("keep-local-work".into());
    let aligned = parent.repo.run_submodule_action(SubmoduleAction::Align { module, plan }, &cancel).unwrap();
    assert_eq!(aligned.outcome, OperationOutcome::Completed);
    assert_eq!(aligned.saved.as_deref(), Some(unpublished.as_str()));
    assert_eq!(child.head().as_deref(), Some(base.as_str()));
    assert_eq!(child.git.text(&["rev-parse", "refs/heads/keep-local-work"]).unwrap(), unpublished);
}

#[test]
fn submodule_alignment_fetches_a_commit_behind_the_advertised_remote_tip() {
    use gitrin_core::submodules::SubmoduleAction;

    let source = Fixture::new();
    source.file("file", "base");
    source.commit("Base");
    let parent = Fixture::new();
    let child = add_test_submodule(&parent, &source, "lib");
    parent.commit("Use base");
    let source_url = format!("file://{}", source.repo.root.display());
    child.git.write(&["remote", "set-url", "origin", &source_url]).unwrap();
    child.git.write(&["config", "protocol.version", "0"]).unwrap();

    source.file("file", "required");
    let target = source.commit("Required commit");
    source.file("file", "further");
    source.commit("Further work");
    assert!(child.oid(&target).is_err());
    parent.repo.git.write(&["update-index", "--cacheinfo", &format!("160000,{target},lib")]).unwrap();

    let module = parent.repo.submodule("lib").unwrap();
    let plan = child.default_checkout_plan().unwrap();
    let aligned = parent.repo.run_submodule_action(
        SubmoduleAction::Align { module, plan }, &AtomicBool::new(false),
    ).unwrap();
    assert_eq!(aligned.outcome, OperationOutcome::Completed);
    assert_eq!(child.head().as_deref(), Some(target.as_str()));
    assert_eq!(fs::read_to_string(child.root.join("file")).unwrap(), "required");
}

#[test]
fn submodule_nested_updates_only_align_descendants_whose_recorded_commit_changed() {
    use gitrin_core::submodules::SubmoduleAction;

    let leaf = Fixture::new();
    leaf.file("file", "first");
    let old_leaf = leaf.commit("First leaf");
    leaf.file("file", "second");
    let new_leaf = leaf.commit("Second leaf");

    let middle = Fixture::new();
    for path in ["changed", "unchanged"] {
        add_test_submodule(&middle, &leaf, path).git.write(&["switch", "--detach", &old_leaf]).unwrap();
    }
    let old_middle = middle.commit("Use both dependencies");
    middle.repo.submodule_checkout("changed").unwrap().git.write(&["switch", "--detach", &new_leaf]).unwrap();
    let new_middle = middle.commit("Change just one dependency");

    let parent = Fixture::new();
    let child = add_test_submodule(&parent, &middle, "middle");
    child.git.write(&["switch", "--detach", &old_middle]).unwrap();
    child.git.write(&["-c", "protocol.file.allow=always", "submodule", "update", "--init", "--recursive"]).unwrap();
    let unchanged = child.submodule_checkout("unchanged").unwrap();
    unchanged.git.write(&["switch", "--detach", &new_leaf]).unwrap();
    let before = parent.commit("Use original middle");
    parent.repo.git.write(&["update-index", "--cacheinfo", &format!("160000,{new_middle},middle")]).unwrap();
    parent.repo.git.write(&["commit", "-m", "Update middle"]).unwrap();

    let first = parent.repo.submodule_updates(&before).unwrap();
    assert_eq!(first.iter().map(|entry| entry.module.path.as_str()).collect::<Vec<_>>(), ["middle", "changed"]);
    let aligned = parent.repo.run_submodule_action(SubmoduleAction::Align {
        module: first[0].module.clone(), plan: first[0].plan.clone(),
    }, &AtomicBool::new(false)).unwrap();
    assert_eq!(aligned.outcome, OperationOutcome::Completed);
    let refreshed = parent.repo.submodule_updates(&before).unwrap();
    assert_eq!(refreshed.iter().map(|entry| entry.module.path.as_str()).collect::<Vec<_>>(), ["changed"]);
    assert_eq!(unchanged.head().as_deref(), Some(new_leaf.as_str()));
}

#[test]
fn needs_init_only_for_folders_outside_repositories() {
    let fixture = Fixture::new();
    let plain = fixture.temp.path().join("plain");
    fs::create_dir(&plain).unwrap();
    fs::write(plain.join("note.txt"), "text").unwrap();
    assert!(gitrin_core::needs_init(&plain).unwrap());
    assert!(!gitrin_core::needs_init(&plain.join("note.txt")).unwrap());
    fs::create_dir(fixture.repo.root.join("nested")).unwrap();
    assert!(!gitrin_core::needs_init(&fixture.repo.root).unwrap());
    assert!(!gitrin_core::needs_init(&fixture.repo.root.join("nested")).unwrap());
    let repo = gitrin_core::init(&plain).unwrap();
    assert!(!gitrin_core::needs_init(&repo.root).unwrap());
}

#[test]
fn accepting_all_conflicts_resolves_text_binary_and_deleted_files_together() {
    let f = Fixture::new();
    for directory in ["x", "y"] { fs::create_dir(f.repo.root.join(directory)).unwrap(); }
    let text = |label: &str| format!("shared\n{label}\nshared\n");
    f.file("notes", &text("base"));
    f.file("removed", "base\n");
    for path in ["x/data", "y/data"] { fs::write(f.repo.root.join(path), b"base\0").unwrap(); }
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    f.file("notes", &text("incoming"));
    fs::remove_file(f.repo.root.join("removed")).unwrap();
    for path in ["x/data", "y/data"] { fs::write(f.repo.root.join(path), b"incoming\0").unwrap(); }
    f.repo.git.write(&["add", "-A"]).unwrap();
    f.commit("topic");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("notes", &text("current"));
    f.file("removed", "current\n");
    for path in ["x/data", "y/data"] { fs::write(f.repo.root.join(path), b"current\0").unwrap(); }
    let head = f.commit("main");
    assert!(f.repo.git.write(&["merge", "topic"]).is_err());
    assert_eq!(f.repo.status().unwrap().iter().filter(|file| file.conflict).count(), 4);

    act(&f.repo, Action::AcceptAllConflicts {
        expected_changes: f.repo.versioned_changes().unwrap().1, head: Some(head), incoming: true, directory: None,
    }).unwrap();

    assert!(f.repo.status().unwrap().iter().all(|file| !file.conflict));
    assert_eq!(fs::read_to_string(f.repo.root.join("notes")).unwrap(), text("incoming"));
    assert!(!f.repo.root.join("removed").exists());
    assert!(f.repo.git.read(&["ls-files", "--", "removed"]).unwrap().is_empty());
    for path in ["x/data", "y/data"] {
        assert_eq!(fs::read(f.repo.root.join(path)).unwrap(), b"incoming\0");
        assert_eq!(f.repo.git.read(&["show", &format!(":{path}")]).unwrap(), b"incoming\0");
    }
}

#[test]
fn discarding_conflicts_restores_head_files_and_removes_files_missing_from_head() {
    let f = Fixture::new();
    f.file("kept", "base\n");
    f.file("removed", "base\n");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    f.file("kept", "incoming\n");
    f.file("removed", "incoming\n");
    f.commit("topic");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("kept", "current\n");
    fs::remove_file(f.repo.root.join("removed")).unwrap();
    f.repo.git.write(&["add", "-A"]).unwrap();
    f.commit("main");
    assert!(f.repo.git.write(&["merge", "topic"]).is_err());
    let conflicts: Vec<_> = f.repo.status().unwrap().into_iter().filter(|file| file.conflict).map(|file| file.path).collect();
    assert_eq!(conflicts, ["kept", "removed"]);
    assert!(f.repo.root.join("removed").exists());

    act(&f.repo, discard_action(&f.repo, None)).unwrap();

    assert_eq!(fs::read_to_string(f.repo.root.join("kept")).unwrap(), "current\n");
    assert!(!f.repo.root.join("removed").exists());
}

fn diverged_topic(f: &Fixture) -> (String, String) {
    f.file("base", "base\n");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    f.file("one", "one\n");
    f.commit("one");
    f.file("two", "two\n");
    let topic = f.commit("two");
    f.repo.git.write(&["switch", "main"]).unwrap();
    f.file("main", "main\n");
    let main = f.commit("main");
    (main, topic)
}

fn merge(f: &Fixture, mode: MergeMode) {
    act_with_plan(&f.repo, Action::Merge {
        source: Selection::Branch { reference: "refs/heads/topic".into() },
        target: "refs/heads/main".into(),
        mode,
    }).unwrap();
}

#[test]
fn squash_merge_adds_one_commit_with_all_source_changes() {
    let f = Fixture::new();
    let (main, topic) = diverged_topic(&f);
    merge(&f, MergeMode::Squash);
    let head = f.repo.head().unwrap();
    assert_eq!(f.repo.git.text(&["rev-parse", "HEAD^@"]).unwrap(), main);
    assert!(f.repo.git.write(&["merge-base", "--is-ancestor", &topic, &head]).is_err());
    assert_eq!(f.repo.git.text(&["show", "HEAD:two"]).unwrap(), "two");
    assert_eq!(f.repo.git.text(&["show", "HEAD:one"]).unwrap(), "one");
    assert!(f.repo.status().unwrap().is_empty());
    assert_eq!(f.repo.operation(), None);
}

#[test]
fn rebase_merge_replays_source_commits_without_a_merge_commit() {
    let f = Fixture::new();
    let (main, topic) = diverged_topic(&f);
    merge(&f, MergeMode::Rebase);
    let titles = f.repo.git.text(&["log", "--format=%s", "-3"]).unwrap();
    assert_eq!(titles, "two\none\nmain");
    assert_eq!(f.repo.git.text(&["rev-parse", "HEAD~2"]).unwrap(), main);
    assert_eq!(f.repo.git.text(&["rev-list", "--merges", "--count", "HEAD"]).unwrap(), "0");
    assert_eq!(f.repo.git.text(&["rev-parse", "refs/heads/topic"]).unwrap(), topic);
    assert!(f.repo.status().unwrap().is_empty());
}

#[test]
fn rebase_merge_fast_forwards_when_the_target_has_no_new_commits() {
    let f = Fixture::new();
    f.file("base", "base\n");
    f.commit("base");
    f.repo.git.write(&["switch", "-c", "topic"]).unwrap();
    f.file("one", "one\n");
    let topic = f.commit("one");
    f.repo.git.write(&["switch", "main"]).unwrap();
    merge(&f, MergeMode::Rebase);
    assert_eq!(f.repo.head().unwrap(), topic);
}

#[test]
fn file_versions_read_both_sides_of_binary_changes() {
    let f = Fixture::new();
    let first = [0x89, b'P', b'N', b'G', 0, 1, 2];
    let second = [0x89, b'P', b'N', b'G', 0, 3, 4, 5];
    fs::write(f.repo.root.join("image one.png"), first).unwrap();
    let added = f.commit("add image");
    let source = DiffSource::Commit { oid: added.clone(), parent: 0 };
    assert_eq!(f.repo.file_version(Some(&source), "image one.png", false).unwrap(), None);
    assert_eq!(f.repo.file_version(Some(&source), "image one.png", true).unwrap().as_deref(), Some(&first[..]));

    fs::write(f.repo.root.join("image one.png"), second).unwrap();
    assert_eq!(f.repo.file_version(None, "image one.png", false).unwrap().as_deref(), Some(&first[..]));
    assert_eq!(f.repo.file_version(None, "image one.png", true).unwrap().as_deref(), Some(&second[..]));
    f.repo.git.write(&["add", "image one.png"]).unwrap();
    let staged = DiffSource::Working { staged: true };
    assert_eq!(f.repo.file_version(Some(&staged), "image one.png", true).unwrap().as_deref(), Some(&second[..]));

    f.repo.git.write(&["mv", "image one.png", "renamed.png"]).unwrap();
    let renamed = f.commit("rename image");
    let source = DiffSource::Commit { oid: renamed, parent: 0 };
    assert_eq!(f.repo.file_version(Some(&source), "image one.png", false).unwrap().as_deref(), Some(&first[..]));
    assert_eq!(f.repo.file_version(Some(&source), "renamed.png", true).unwrap().as_deref(), Some(&second[..]));

    fs::remove_file(f.repo.root.join("renamed.png")).unwrap();
    assert_eq!(f.repo.file_version(None, "renamed.png", true).unwrap(), None);
    assert!(f.repo.file_version(None, "../outside.png", true).is_err());
}

/// A bare remote whose `pack` program (receive-pack or upload-pack) fails its first `failures`
/// calls with `message`. Returns the remote and a file with one line per call.
#[cfg(unix)]
fn flaky_remote(f: &Fixture, pack: &str, failures: u32, message: &str) -> (Git, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let remote_dir = f.temp.path().join(format!("remote-{pack}"));
    fs::create_dir(&remote_dir).unwrap();
    let remote = Git::new(&remote_dir);
    remote.write(&["init", "--bare", "-b", "main"]).unwrap();
    let calls = f.temp.path().join(format!("{pack}-calls"));
    let script = f.temp.path().join(format!("flaky-{pack}"));
    let failing = format!("echo '{message}' >&2\nexit 128");
    fs::write(&script, format!(
        "#!/bin/sh\necho call >> '{}'\nif [ $(wc -l < '{}') -le {failures} ]; then\n{failing}\nfi\nexec git-{pack} \"$@\"\n",
        calls.display(), calls.display(),
    )).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    f.repo.git.write(&["remote", "add", "origin", remote_dir.to_str().unwrap()]).unwrap();
    let key = if pack == "receive-pack" { "remote.origin.receivepack" } else { "remote.origin.uploadpack" };
    f.repo.git.write(&["config", key, script.to_str().unwrap()]).unwrap();
    (remote, calls)
}

#[cfg(unix)]
fn call_count(calls: &Path) -> usize {
    fs::read_to_string(calls).map(|text| text.lines().count()).unwrap_or(0)
}

#[cfg(unix)]
#[test]
fn publishing_a_new_branch_retries_after_the_connection_drops() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    let initial = f.commit("initial");
    let (remote, calls) = flaky_remote(&f, "receive-pack", 1,
        "send-pack: unexpected disconnect while reading sideband packet");
    f.repo.publish_branch("origin", "refs/heads/main", &AtomicBool::new(false)).unwrap();
    assert_eq!(call_count(&calls), 2);
    assert_eq!(remote.text(&["rev-parse", "main"]).unwrap(), initial);
    assert_eq!(f.repo.git.text(&["rev-parse", "--abbrev-ref", "main@{upstream}"]).unwrap(), "origin/main");
}

#[cfg(unix)]
#[test]
fn a_push_the_remote_already_has_is_not_sent_again() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    let initial = f.commit("initial");
    let (remote, calls) = flaky_remote(&f, "receive-pack", 1, "fatal: the remote end hung up unexpectedly");
    // The remote stored the commit, but the connection dropped before Gitrin heard back.
    f.repo.git.write(&["push", remote_path(&remote).as_str(), "main"]).unwrap();
    act(&f.repo, Action::Push {
        remote: "origin".into(),
        reference: "refs/heads/main".into(),
        submodule_plan: None,
        publish: false,
    }).unwrap();
    assert_eq!(call_count(&calls), 1);
    assert_eq!(remote.text(&["rev-parse", "main"]).unwrap(), initial);
}

#[cfg(unix)]
#[test]
fn a_refused_push_is_reported_without_retrying() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    f.commit("initial");
    let (remote, calls) = flaky_remote(&f, "receive-pack", 5,
        "fatal: Authentication failed for the remote end hung up unexpectedly");
    let error = f.repo.publish_branch("origin", "refs/heads/main", &AtomicBool::new(false)).unwrap_err();
    assert!(error.contains("Authentication failed"), "{error}");
    assert!(!error.contains("再試行"), "{error}");
    assert_eq!(call_count(&calls), 1);
    assert!(remote.text(&["rev-parse", "--verify", "main"]).is_err());
}

#[cfg(unix)]
#[test]
fn a_push_retries_at_most_three_times_and_keeps_every_reason() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    f.commit("initial");
    let (_, calls) = flaky_remote(&f, "receive-pack", 5, "fatal: the remote end hung up unexpectedly");
    let error = f.repo.publish_branch("origin", "refs/heads/main", &AtomicBool::new(false)).unwrap_err();
    assert_eq!(call_count(&calls), 3);
    assert!(error.contains("Push の再試行に失敗しました"), "{error}");
}

#[cfg(unix)]
#[test]
fn fetch_retries_after_the_connection_drops() {
    let f = Fixture::new();
    f.file("a", "initial\n");
    let initial = f.commit("initial");
    let (remote, calls) = flaky_remote(&f, "upload-pack", 1, "fatal: early EOF");
    f.repo.git.write(&["push", remote_path(&remote).as_str(), "main"]).unwrap();
    act(&f.repo, Action::Fetch).unwrap();
    assert_eq!(call_count(&calls), 2);
    assert_eq!(f.repo.git.text(&["rev-parse", "origin/main"]).unwrap(), initial);
}

#[cfg(unix)]
fn remote_path(remote: &Git) -> String {
    remote.text(&["rev-parse", "--absolute-git-dir"]).unwrap()
}

#[test]
fn ignore_path_untracks_and_appends_an_anchored_rule() {
    let f = Fixture::new();
    fs::create_dir_all(f.repo.root.join("build/out")).unwrap();
    f.file("build/out/a.bin", "a\n");
    f.file("notes [1].txt", "keep\n");
    f.file("nested.txt", "nested\n");
    f.file(".gitignore", "*.tmp");
    f.commit("initial");
    f.file("notes [1].txt", "edited\n");
    f.file("local.env", "secret\n");
    let root = f.repo.root.to_str().unwrap().to_string();
    let ignore = |path: &str| act(&f.repo, Action::IgnorePath { root: root.clone(), path: path.into() });

    ignore("notes [1].txt").unwrap();
    ignore("build/").unwrap();
    ignore("local.env").unwrap();
    ignore("local.env").unwrap();
    assert!(ignore("../outside/").is_err());

    assert_eq!(
        fs::read_to_string(f.repo.root.join(".gitignore")).unwrap(),
        "*.tmp\n/notes \\[1].txt\n/build/\n/local.env\n"
    );
    assert_eq!(f.repo.git.text(&["ls-files"]).unwrap(), ".gitignore\nnested.txt");
    assert_eq!(fs::read_to_string(f.repo.root.join("notes [1].txt")).unwrap(), "edited\n");
    assert!(f.repo.root.join("build/out/a.bin").exists());
    assert_eq!(
        f.repo.git.text(&["status", "--porcelain", "--untracked-files=all"]).unwrap(),
        " M .gitignore\nD  build/out/a.bin\nD  \"notes [1].txt\""
    );
}
