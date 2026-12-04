use crate::{
    git::{decode, pathname, Git, Result},
    model::{Action, ActionResult, OperationOutcome, OperationPlan, Selection},
    repository::{check_oid, check_path},
    Repository,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Submodule {
    pub owner: String,
    pub root: String,
    pub path: String,
    pub name: String,
    pub url: Option<String>,
    pub local_url: Option<String>,
    pub recorded: Option<String>,
    pub indexed: Option<String>,
    pub head: Option<String>,
    pub dirty: bool,
    pub conflict: bool,
    pub current_side: Option<String>,
    pub incoming_side: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmoduleFamily {
    pub root: String,
    pub current: String,
    pub entries: Vec<Submodule>,
}

#[derive(Serialize)]
pub struct SubmoduleCommit {
    pub oid: String,
    pub subject: String,
    pub added: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmoduleUpdate {
    pub module: Submodule,
    pub plan: OperationPlan,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum SubmoduleAction {
    Add {
        path: String,
        url: String,
        existing: bool,
    },
    Initialize {
        module: Submodule,
    },
    Align {
        module: Submodule,
        plan: OperationPlan,
    },
    Deinitialize {
        module: Submodule,
    },
    Remove {
        module: Submodule,
    },
    SyncUrl {
        module: Submodule,
    },
    UseCheckout {
        module: Submodule,
    },
}

#[derive(Clone, Default)]
struct Links {
    recorded: Option<String>,
    indexed: Option<String>,
    current_side: Option<String>,
    incoming_side: Option<String>,
    conflict: bool,
}

fn records(bytes: &[u8]) -> impl Iterator<Item = (&str, &str)> {
    bytes
        .split(|byte| *byte == 0)
        .filter_map(|record| std::str::from_utf8(record).ok()?.split_once('\t'))
}

impl Repository {
    /// Tracked gitlinks from the index and HEAD. Reading them lists every tracked file,
    /// so the result is reused while the index file and HEAD are unchanged.
    fn gitlinks(&self) -> Result<BTreeMap<String, Links>> {
        type Key = (PathBuf, Option<(u64, Option<std::time::SystemTime>, u64)>, Option<String>);
        static CACHE: std::sync::Mutex<Vec<(Key, BTreeMap<String, Links>)>> = std::sync::Mutex::new(Vec::new());
        // A temporary index (`Git::with_index`) is short-lived, so only the real index is cached.
        let cacheable = !self.git.uses_custom_index();
        let index_file = self.git_dir.join("index");
        let metadata = fs::metadata(&index_file).ok().map(|metadata| {
            #[cfg(unix)]
            let identity = std::os::unix::fs::MetadataExt::ino(&metadata);
            #[cfg(not(unix))]
            let identity = 0;
            (metadata.len(), metadata.modified().ok(), identity)
        });
        let head = self.head();
        let key: Key = (index_file, metadata, head.clone());
        if cacheable {
            let mut cache = CACHE.lock().unwrap();
            if let Some(position) = cache.iter().position(|(cached, _)| *cached == key) {
                // Keep recently used repositories, so walking many submodules each refresh stays cached.
                let entry = cache.remove(position);
                let links = entry.1.clone();
                cache.push(entry);
                return Ok(links);
            }
        }

        let index = self.git.read(&["ls-files", "--stage", "-z"])?;
        let mut links = BTreeMap::<String, Links>::new();
        for (meta, path) in records(&index) {
            let mut fields = meta.split(' ');
            if fields.next() != Some("160000") {
                continue;
            }
            let Some(oid) = fields.next() else { continue };
            let entry = links.entry(path.into()).or_default();
            match fields.next() {
                Some("0") => entry.indexed = Some(oid.into()),
                Some("2") => {
                    entry.conflict = true;
                    entry.current_side = Some(oid.into());
                }
                Some("3") => {
                    entry.conflict = true;
                    entry.incoming_side = Some(oid.into());
                }
                Some("1") => entry.conflict = true,
                _ => {}
            }
        }
        let tree = if head.is_some() {
            self.git.read(&["ls-tree", "-rz", "HEAD"])?
        } else {
            Vec::new()
        };
        for (meta, path) in records(&tree) {
            if let Some(oid) = meta.strip_prefix("160000 commit ") {
                links.entry(path.into()).or_default().recorded = Some(oid.into());
            }
        }
        if cacheable {
            let mut cache = CACHE.lock().unwrap();
            cache.retain(|(cached, _)| cached.0 != key.0);
            cache.push((key, links.clone()));
            if cache.len() > 128 {
                cache.remove(0);
            }
        }
        Ok(links)
    }

    /// Enumerate tracked gitlinks, including staged additions, deletions and conflict sides.
    pub fn submodules(&self) -> Result<Vec<Submodule>> {
        let links = self.gitlinks()?;
        if links.is_empty() {
            return Ok(Vec::new());
        }

        let sections = self.module_config()?;
        let status = self.git.read(&[
            "status",
            "--porcelain=v2",
            "-z",
            "--ignore-submodules=none",
            "--untracked-files=normal",
        ])?;
        let dirty: HashMap<_, _> = status
            .split(|byte| *byte == 0)
            .filter_map(|record| {
                let line = std::str::from_utf8(record).ok()?;
                let mut words = line.splitn(9, ' ');
                if words.next()? != "1" {
                    return None;
                }
                words.next()?;
                let flags = words.next()?.strip_prefix('S')?;
                Some((words.nth(5)?, flags.as_bytes().get(1..) != Some(b"..")))
            })
            .collect();
        let values: HashMap<_, _> = sections
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let names: HashMap<_, _> = sections
            .iter()
            .filter_map(|(key, value)| {
                Some((
                    value.as_str(),
                    key.strip_prefix("submodule.")?.strip_suffix(".path")?,
                ))
            })
            .collect();
        let local = self.git.read(&["config", "--local", "--null", "--list"])?;
        let local: HashMap<_, _> = local
            .split(|byte| *byte == 0)
            .filter_map(|item| std::str::from_utf8(item).ok()?.split_once('\n'))
            .collect();
        let mut result = Vec::with_capacity(links.len());
        for (path, link) in links {
            let path = path.as_str();
            if check_path(path).is_err() {
                continue;
            }
            let target = self.root.join(path);
            let name = names.get(path).copied();
            let key = name.map(|name| format!("submodule.{name}.url"));
            let head = if target.join(".git").exists()
                && target.canonicalize().ok().as_ref() == Some(&target)
            {
                Git::new(&target)
                    .text(&["rev-parse", "--verify", "HEAD"])
                    .ok()
            } else {
                None
            };
            result.push(Submodule {
                owner: pathname(&self.root)?.into(),
                root: pathname(&target)?.into(),
                path: path.into(),
                name: target
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(path)
                    .into(),
                url: key
                    .as_ref()
                    .and_then(|key| values.get(key.as_str()))
                    .map(|url| (*url).into()),
                local_url: key
                    .as_ref()
                    .and_then(|key| local.get(key.as_str()))
                    .map(|url| (*url).into()),
                recorded: link.recorded,
                indexed: link.indexed,
                head,
                dirty: dirty.get(path).copied().unwrap_or(false),
                conflict: link.conflict,
                current_side: link.current_side,
                incoming_side: link.incoming_side,
            });
        }
        Ok(result)
    }

    fn module_config(&self) -> Result<Vec<(String, String)>> {
        let path = self.root.join(".gitmodules");
        let bytes = match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_file() => self.git.read(&[
                "config",
                "--no-includes",
                "--null",
                "--file",
                ".gitmodules",
                "--list",
            ])?,
            Ok(_) => return Err(".gitmodules は通常のファイルである必要があります".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
        };
        Ok(decode(&bytes)
            .split('\0')
            .filter_map(|entry| {
                let (key, value) = entry.split_once('\n')?;
                Some((key.into(), value.into()))
            })
            .collect())
    }

    pub fn submodule_checkout(&self, path: &str) -> Result<Repository> {
        check_path(path)?;
        let target = self.root.join(path);
        if !target.join(".git").exists() || target.canonicalize().ok().as_ref() != Some(&target) {
            return Err(format!("サブモジュールを開けません\n{path}"));
        }
        let repo = Repository::open(&target)?;
        if repo.root != target || self.common == repo.common {
            return Err(format!("サブモジュールを開けません\n{path}"));
        }
        Ok(repo)
    }

    pub fn submodule_member(&self, root: &Path) -> Result<Repository> {
        let error = "現在の親子関係に含まれるリポジトリを選んでください";
        let mut remaining = root.strip_prefix(&self.root).map_err(|_| error)?;
        let mut repo = self.clone();
        while !remaining.as_os_str().is_empty() {
            let module = repo
                .submodules()?
                .into_iter()
                .find(|module| module.head.is_some() && remaining.starts_with(&module.path))
                .ok_or(error)?;
            remaining = remaining.strip_prefix(&module.path).unwrap();
            repo = repo.submodule_checkout(&module.path)?;
        }
        Ok(repo)
    }

    pub fn submodule(&self, path: &str) -> Result<Submodule> {
        self.submodules()?
            .into_iter()
            .find(|module| module.path == path)
            .ok_or_else(|| format!("サブモジュールが見つかりません\n{path}"))
    }

    pub fn superproject_chain(&self) -> Result<Vec<Repository>> {
        let mut chain = vec![self.clone()];
        loop {
            let child = chain.last().unwrap();
            let root = child
                .git
                .text(&["rev-parse", "--show-superproject-working-tree"])?;
            if root.is_empty() {
                break;
            }
            let parent = Repository::open(Path::new(&root))?;
            let Ok(path) = child.root.strip_prefix(&parent.root) else {
                break;
            };
            if path.as_os_str().is_empty() || parent.submodule(pathname(path)?).is_err() {
                break;
            }
            chain.push(parent);
        }
        chain.reverse();
        Ok(chain)
    }

    pub fn submodule_family(&self) -> Result<SubmoduleFamily> {
        let chain = self.superproject_chain()?;
        let mut entries = Vec::new();
        for (depth, repo) in chain.iter().enumerate().rev() {
            let mut children = repo.submodules()?;
            if let Some(next) = chain.get(depth + 1) {
                if let Some(index) = children
                    .iter()
                    .position(|module| Path::new(&module.root) == next.root)
                {
                    children.splice(index + 1..index + 1, entries);
                }
            }
            entries = children;
        }
        Ok(SubmoduleFamily {
            root: pathname(&chain[0].root)?.into(),
            current: pathname(&self.root)?.into(),
            entries,
        })
    }

    pub fn submodule_updates(&self, before: &str) -> Result<Vec<SubmoduleUpdate>> {
        check_oid(before)?;
        let previous = self.gitlinks_at(before)?;
        let mut updates = Vec::new();
        for module in self.submodules()? {
            let old = previous.get(&module.path).map(String::as_str);
            if module.recorded.as_deref() != old {
                self.collect_submodule_updates(module, old, &mut updates)?;
            }
        }
        Ok(updates)
    }

    fn gitlinks_at(&self, oid: &str) -> Result<HashMap<String, String>> {
        let tree = self.git.read(&["ls-tree", "-rz", oid])?;
        Ok(records(&tree)
            .filter_map(|(meta, path)| {
                Some((path.into(), meta.strip_prefix("160000 commit ")?.into()))
            })
            .collect())
    }

    fn collect_submodule_updates(
        &self,
        module: Submodule,
        previous: Option<&str>,
        updates: &mut Vec<SubmoduleUpdate>,
    ) -> Result<()> {
        if module.conflict || module.indexed.is_none() || module.head.is_none() {
            return Ok(());
        }
        let child = self.submodule_checkout(&module.path)?;
        let start = module.head.as_deref().unwrap();
        let target = module.indexed.as_deref().unwrap();
        let changed = start != target;
        let trees = if child.oid(target).is_err() {
            None
        } else if let Some(old) = previous {
            if child.oid(old).is_ok() {
                Some((child.gitlinks_at(old)?, child.gitlinks_at(target)?))
            } else {
                None
            }
        } else {
            Some((HashMap::new(), child.gitlinks_at(target)?))
        };
        if changed {
            updates.push(SubmoduleUpdate {
                plan: child.default_checkout_plan()?,
                module,
            });
        }
        if let Some((old, new)) = trees {
            for mut entry in child.submodules()? {
                let Some(indexed) = new.get(&entry.path) else {
                    continue;
                };
                let previous = old.get(&entry.path);
                if previous == Some(indexed) {
                    continue;
                }
                entry.indexed = Some(indexed.clone());
                entry.recorded = Some(indexed.clone());
                child.collect_submodule_updates(entry, previous.map(String::as_str), updates)?;
            }
        }
        Ok(())
    }

    pub fn submodule_comparison(&self, path: &str) -> Result<Vec<SubmoduleCommit>> {
        let module = self.submodule(path)?;
        let child = self.submodule_checkout(path)?;
        let mut ranges = Vec::new();
        if module.conflict {
            ranges.push((
                module.current_side.as_deref(),
                module.incoming_side.as_deref(),
            ));
        } else {
            if module.recorded != module.indexed {
                ranges.push((module.recorded.as_deref(), module.indexed.as_deref()));
            }
            if module.indexed != module.head {
                ranges.push((module.indexed.as_deref(), module.head.as_deref()));
            }
        }
        let mut commits = Vec::new();
        for (before, after) in ranges {
            let (Some(before), Some(after)) = (before, after) else {
                continue;
            };
            let range = format!("{before}...{after}");
            let output = child.git.read(&[
                "log",
                "-z",
                "--left-right",
                "--topo-order",
                "--max-count=101",
                "--format=%m%H%x09%s",
                &range,
                "--",
            ])?;
            for (entry, subject) in records(&output) {
                if entry.len() > 1
                    && !commits.iter().any(|c: &SubmoduleCommit| {
                        c.oid == entry[1..] && c.added == entry.starts_with('>')
                    })
                {
                    commits.push(SubmoduleCommit {
                        oid: entry[1..].into(),
                        subject: subject.into(),
                        added: entry.starts_with('>'),
                    });
                }
            }
        }
        Ok(commits)
    }

    pub fn default_checkout_plan(&self) -> Result<OperationPlan> {
        let (changes, version) = self.versioned_changes()?;
        let include = changes
            .iter()
            .filter(|file| file.unstaged != '.' && !file.conflict && !file.submodule)
            .map(|file| file.path.clone())
            .collect();
        Ok(OperationPlan {
            root: pathname(&self.root)?.into(),
            branch: self.branch(),
            head: self.head(),
            version,
            changes,
            include,
            partial: Vec::new(),
            ready: true,
            save_branch: None,
        })
    }

    fn checked_module(&self, expected: &Submodule) -> Result<Submodule> {
        let current = self.submodule(&expected.path)?;
        if current.owner != expected.owner
            || current.root != expected.root
            || current.recorded != expected.recorded
            || current.indexed != expected.indexed
            || current.head != expected.head
            || current.conflict != expected.conflict
            || current.current_side != expected.current_side
            || current.incoming_side != expected.incoming_side
            || current.url != expected.url
            || current.local_url != expected.local_url
        {
            return Err(format!(
                "サブモジュールの状態が変わりました\n{}",
                expected.path
            ));
        }
        Ok(current)
    }

    pub fn run_submodule_action(
        &self,
        action: SubmoduleAction,
        cancel: &AtomicBool,
    ) -> Result<ActionResult> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Git 操作をキャンセルしました".into());
        }
        let (module, removing) = match &action {
            SubmoduleAction::Add {
                path,
                url,
                existing,
            } => {
                self.add_submodule(path, url, *existing, cancel)?;
                return Ok(ActionResult::default());
            }
            SubmoduleAction::Initialize { module }
            | SubmoduleAction::Align { module, .. }
            | SubmoduleAction::SyncUrl { module }
            | SubmoduleAction::UseCheckout { module } => (module, false),
            SubmoduleAction::Remove { module } | SubmoduleAction::Deinitialize { module } => {
                (module, true)
            }
        };
        let current = self.checked_module(module)?;
        let path = current.path.as_str();
        if removing || matches!(action, SubmoduleAction::SyncUrl { .. }) {
            if self.operation().is_some() || current.conflict {
                return Err("進行中の操作を完了してからサブモジュールを変更してください".into());
            }
        }
        match action {
            SubmoduleAction::Add { .. } => unreachable!(),
            SubmoduleAction::Initialize { .. } => {
                if current.conflict || current.head.is_some() || current.indexed.is_none() {
                    return Err("未取得のサブモジュールを選んでください".into());
                }
                let target = self.check_submodule_path(path)?;
                if target.exists()
                    && fs::read_dir(&target)
                        .map_err(|error| error.to_string())?
                        .next()
                        .is_some()
                {
                    return Err(format!("取得先のフォルダにファイルが残っています\n{path}"));
                }
                self.git.network(
                    &["submodule", "update", "--init", "--checkout", "--", path],
                    cancel,
                )?;
            }
            SubmoduleAction::Align { plan, .. } => {
                if current.conflict {
                    return Err("親で参照の競合を解決してください".into());
                }
                let target = current
                    .indexed
                    .as_deref()
                    .ok_or("親が指定するコミットがありません")?;
                let child = self.submodule_checkout(path)?;
                if current.head.as_deref() == Some(target) {
                    return Ok(ActionResult::default());
                }
                if child.oid(target).is_err() {
                    let branch = child
                        .branch()
                        .and_then(|branch| branch.strip_prefix("refs/heads/").map(str::to_owned));
                    let remote = branch
                        .and_then(|branch| {
                            child
                                .git
                                .text(&["config", "--get", &format!("branch.{branch}.remote")])
                                .ok()
                        })
                        .unwrap_or_else(|| "origin".into());
                    if !child.remotes()?.contains(&remote) {
                        return Err("子の取得先が設定されていません".into());
                    }
                    child
                        .git
                        .network(&["fetch", "--no-recurse-submodules", "--", &remote], cancel)?;
                    if child.oid(target).is_err() {
                        child.git.network(
                            &["fetch", "--no-recurse-submodules", "--", &remote, target],
                            cancel,
                        )?;
                    }
                }
                self.checked_module(&current)?;
                if cancel.load(Ordering::Relaxed) {
                    return Err("Git 操作をキャンセルしました".into());
                }
                let mut retained = None;
                if let Some(head) = &current.head {
                    if child.branch().is_none()
                        && child.operation().is_none()
                        && child.checkout_changes()?.is_empty()
                        && child
                            .git
                            .read(&["merge-base", "--is-ancestor", head, target])
                            .is_err()
                        && !child.has_retaining_ref(head)?
                    {
                        let (changes, version) = child.versioned_changes()?;
                        if !plan.ready
                            || !child.matches_operation_plan(&plan, &changes, &version)?
                        {
                            return Err(
                                "子の作業状態が変わりました。確認してからやり直してください".into(),
                            );
                        }
                        let Some(name) = &plan.save_branch else {
                            return Ok(ActionResult {
                                outcome: OperationOutcome::NameBranch,
                                ..Default::default()
                            });
                        };
                        child.check_save_branch(name)?;
                        child.git.write(&["branch", "--no-track", name, head])?;
                        retained = Some(head.clone());
                    }
                }
                let result = child.run_operation(
                    Action::Move {
                        selection: Selection::Commit { oid: target.into() },
                        create_tracking: false,
                    },
                    Some(plan),
                    cancel,
                )?;
                return Ok(ActionResult {
                    saved: result.saved.or(retained),
                    ..result
                });
            }
            SubmoduleAction::Deinitialize { .. } | SubmoduleAction::Remove { .. } => {
                self.check_submodule_path(path)?;
                if current.head.is_some() {
                    self.submodule_checkout(path)?
                        .check_removable(current.indexed.as_deref())?;
                } else if self.root.join(path).exists()
                    && fs::read_dir(self.root.join(path))
                        .map_err(|error| error.to_string())?
                        .next()
                        .is_some()
                {
                    return Err(format!("作業フォルダにファイルが残っています\n{path}"));
                }
                if matches!(action, SubmoduleAction::Remove { .. }) {
                    self.git.write(&["rm", "--", path])?;
                } else {
                    if self.root.join(path).join(".git").is_dir() {
                        self.git
                            .write(&["submodule", "absorbgitdirs", "--", path])?;
                    }
                    self.git.write(&["submodule", "deinit", "--", path])?;
                }
            }
            SubmoduleAction::SyncUrl { .. } => {
                if current.url.is_none() || current.head.is_none() {
                    return Err("取得済みのサブモジュールを選んでください".into());
                }
                self.submodule_checkout(path)?;
                self.git.write(&["submodule", "sync", "--", path])?;
            }
            SubmoduleAction::UseCheckout { .. } => {
                if !current.conflict {
                    return Err("親の参照に競合がありません".into());
                }
                let child = self.submodule_checkout(path)?;
                if child.operation().is_some() {
                    return Err("子の操作を完了してください".into());
                }
                let oid = child.head().ok_or("子のコミットがありません")?;
                if Some(&oid) != current.head.as_ref() {
                    return Err("子のコミットが変更されました".into());
                }
                self.stage_gitlink(path, &oid)?;
            }
        }
        Ok(ActionResult {
            outcome: OperationOutcome::Completed,
            ..Default::default()
        })
    }

    pub(crate) fn stage_gitlink(&self, path: &str, oid: &str) -> Result<()> {
        check_path(path)?;
        check_oid(oid)?;
        let cache = format!("160000,{oid},{path}");
        self.git
            .write(&["update-index", "--add", "--cacheinfo", &cache])?;
        Ok(())
    }

    fn check_submodule_path(&self, path: &str) -> Result<PathBuf> {
        check_path(path)?;
        let mut target = self.root.clone();
        for part in Path::new(path).components() {
            if part.as_os_str().eq_ignore_ascii_case(".git") {
                return Err("Git の管理フォルダは指定できません".into());
            }
            target.push(part);
            match fs::symlink_metadata(&target) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => return Err(format!("フォルダを指定してください\n{}", target.display())),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        Ok(target)
    }

    fn add_submodule(
        &self,
        path: &str,
        url: &str,
        existing: bool,
        cancel: &AtomicBool,
    ) -> Result<()> {
        if self.operation().is_some() {
            return Err("進行中の操作を完了してください".into());
        }
        let target = self.check_submodule_path(path)?;
        let path = pathname(target.strip_prefix(&self.root).unwrap())?;
        if self.submodules()?.iter().any(|module| module.path == path) {
            return Err("そのパスはすでに登録されています".into());
        }
        self.module_config()?;
        if existing {
            let child = self.submodule_checkout(path)?;
            if child.head().is_none() {
                return Err("子にコミットを作成してください".into());
            }
            let remote = if url.is_empty() {
                child
                    .git
                    .text(&["remote", "get-url", "origin"])
                    .map_err(|_| "取得元の URL を指定してください".to_owned())?
            } else {
                url.into()
            };
            if remote.contains(['\r', '\n']) {
                return Err("取得元の URL を1行で入力してください".into());
            }
            self.git.write(&["submodule", "add", "--", &remote, path])?;
        } else {
            if url.trim().is_empty() || url.contains(['\r', '\n']) {
                return Err("取得元の URL を1行で入力してください".into());
            }
            if target.join(".git").exists() {
                return Err("既存のリポジトリの登録を選んでください".into());
            }
            self.git
                .network(&["submodule", "add", "--", url, path], cancel)?;
        }
        Ok(())
    }

    fn has_retaining_ref(&self, head: &str) -> Result<bool> {
        Ok(!self
            .git
            .text(&[
                "for-each-ref",
                "--count=1",
                "--contains",
                head,
                "--format=%(refname)",
                "refs/heads",
                "refs/remotes",
                "refs/tags",
            ])?
            .is_empty())
    }

    fn check_removable(&self, indexed: Option<&str>) -> Result<()> {
        if self.operation().is_some()
            || !self
                .git
                .read(&[
                    "status",
                    "--porcelain=v2",
                    "-z",
                    "--untracked-files=all",
                    "--ignored",
                    "--ignore-submodules=none",
                ])?
                .is_empty()
        {
            return Err(format!(
                "子のファイルや作業が残っています\n{}",
                self.root.display()
            ));
        }
        if let Some(head) = self.head().filter(|head| Some(head.as_str()) != indexed) {
            if !self.has_retaining_ref(&head)? {
                return Err(format!("子のコミットをブランチに保存してください\n{head}"));
            }
        }
        for module in self
            .submodules()?
            .into_iter()
            .filter(|module| module.head.is_some())
        {
            self.submodule_checkout(&module.path)?
                .check_removable(module.indexed.as_deref())?;
        }
        Ok(())
    }
}
