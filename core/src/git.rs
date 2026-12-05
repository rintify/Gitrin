use std::{
    ffi::{OsStr, OsString},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{ChildStdout, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

mod progress;
pub use progress::ProgressReporter;

pub type Result<T> = std::result::Result<T, String>;

pub(crate) enum PushResult {
    Sent,
    NeedsPull(String),
}

/// The remote branch of an interrupted push, compared with the commit being sent.
enum RemoteBranch {
    Absent,
    Behind,
    Contains,
}

pub static NETWORK_AUTH: std::sync::OnceLock<fn() -> Vec<String>> = std::sync::OnceLock::new();
pub const NETWORK_DISABLED: &str = "通信はオフです\nメニューバーの通信設定からオンにできます";
static NETWORK_GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn network_enabled() -> bool {
    NETWORK_GENERATION.load(Ordering::Acquire) % 2 == 0
}

pub fn set_network_enabled(enabled: bool) {
    let mut generation = NETWORK_GENERATION.load(Ordering::Acquire);
    while enabled != (generation % 2 == 0) {
        match NETWORK_GENERATION.compare_exchange_weak(
            generation, generation.wrapping_add(1), Ordering::AcqRel, Ordering::Acquire,
        ) {
            Ok(_) => return,
            Err(current) => generation = current,
        }
    }
}

pub fn network_ticket() -> Result<u64> {
    let generation = NETWORK_GENERATION.load(Ordering::Acquire);
    if generation % 2 == 0 { Ok(generation) } else { Err(NETWORK_DISABLED.into()) }
}

pub fn network_active(ticket: u64) -> bool {
    NETWORK_GENERATION.load(Ordering::Acquire) == ticket
}

const STDERR_LIMIT: usize = 256 * 1024;
/// How many times a remote command runs when the connection drops before it finishes.
const NETWORK_ATTEMPTS: u32 = 3;
/// A remote command stops only when Git has written nothing for this long. A slow transfer
/// that keeps reporting progress runs until it finishes or the user cancels it.
const NETWORK_STALL: Duration = Duration::from_secs(10 * 60);

struct Execution<'a> {
    input: Option<&'a [u8]>,
    env: &'a [(&'a str, String)],
    read_only: bool,
    accepted: &'a [i32],
    cancel: Option<&'a AtomicBool>,
    progress: Option<ProgressReporter<'a>>,
    network: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Git {
    cwd: PathBuf,
    index: Option<PathBuf>,
}

impl Git {
    pub fn new(cwd: impl Into<PathBuf>) -> Self {
        Self { cwd: cwd.into(), index: None }
    }

    pub(crate) fn with_index(&self, path: &Path) -> Self {
        Self { cwd: self.cwd.clone(), index: Some(path.into()) }
    }

    pub(crate) fn uses_custom_index(&self) -> bool {
        self.index.is_some()
    }

    pub fn read(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.run(args, None, true, &[0])
    }

    pub fn text(&self, args: &[&str]) -> Result<String> {
        Ok(decode(&self.read(args)?)
            .trim_end_matches(['\n', '\r'])
            .into())
    }

    pub(crate) fn read_prefix(
        &self,
        args: &[&str],
        limit: usize,
        cancel: &AtomicBool,
    ) -> Result<(Vec<u8>, bool)> {
        self.collect(
            args,
            Execution { input: None, env: &[], read_only: true, accepted: &[0], cancel: Some(cancel), progress: None, network: None },
            move |stdout| {
                let mut bytes = Vec::new();
                stdout.take((limit + 1) as u64).read_to_end(&mut bytes)?;
                let truncated = bytes.len() > limit;
                bytes.truncate(limit);
                Ok(((bytes, truncated), false, truncated))
            },
            |_, status, stderr| Err(failure_message(status, stderr, &[])),
        )
    }

    pub fn write(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.run(args, None, false, &[0])
    }

    pub(crate) fn write_cancellable(&self, args: &[&str], cancel: &AtomicBool) -> Result<Vec<u8>> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Git 操作をキャンセルしました".into());
        }
        self.output(args, Execution {
            input: None, env: &[], read_only: false, accepted: &[0],
            cancel: Some(cancel), progress: None, network: None,
        })
    }

    pub(crate) fn read_input(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
        self.run(args, Some(input), true, &[0])
    }

    pub fn input(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
        self.run(args, Some(input), false, &[0])
    }

    pub(crate) fn input_with_env(
        &self,
        args: &[&str],
        input: &[u8],
        env: &[(&str, String)],
    ) -> Result<Vec<u8>> {
        self.output(
            args,
            Execution { input: Some(input), env, read_only: false, accepted: &[0], cancel: None, progress: None, network: None },
        )
    }

    pub fn diff(&self, args: &[&str], untracked: bool) -> Result<Vec<u8>> {
        self.run(
            args,
            None,
            true,
            if untracked { &[0, 1] } else { &[0] },
        )
    }

    pub(crate) fn graph_topology(&self, tips: &[String]) -> Result<Vec<u8>> {
        let input = tips.join("\n");
        self.collect(
            &["rev-list", "--topo-order", "--parents", "--ignore-missing", "--stdin", "--"],
            Execution {
                input: Some(input.as_bytes()),
                env: &[],
                read_only: true,
                accepted: &[0],
                cancel: None,
                progress: None,
                network: None,
            },
            |mut stdout| {
                let mut output = Vec::new();
                stdout.read_to_end(&mut output)?;
                Ok((output, false, false))
            },
            command_failure,
        )
    }

    /// Runs a remote Git command. Commands that only read the remote are repeated after a
    /// dropped connection; other commands report the first failure.
    pub fn network(&self, args: &[&str], cancel: &AtomicBool) -> Result<Vec<u8>> {
        self.network_with_retry(args, cancel, || repeatable(args))
    }

    /// Runs a remote Git command and repeats it after a dropped connection while `may_retry` allows.
    pub(crate) fn network_with_retry(
        &self,
        args: &[&str],
        cancel: &AtomicBool,
        may_retry: impl Fn() -> bool,
    ) -> Result<Vec<u8>> {
        retry_network(cancel, may_retry, || self.network_output(&[], args, cancel, None, command_failure))
    }

    pub(crate) fn network_with_progress(
        &self,
        subcommand: &[&str],
        args: &[&str],
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<Vec<u8>> {
        let repeat = repeatable(subcommand) || subcommand.is_empty() && repeatable(args);
        retry_network(cancel, || repeat, || {
            self.network_output(subcommand, args, cancel, progress, command_failure)
        })
    }

    /// Pushes `refspec` and recovers from a dropped connection. Before each retry the remote
    /// branch is read again: a branch that already has the commit counts as sent, and the push is
    /// repeated only while the remote branch is absent or still behind the approved commit.
    pub(crate) fn push(
        &self,
        remote: &str,
        args: &[&str],
        refspec: &str,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<PushResult> {
        let push_urls = self.text(&["remote", "get-url", "--push", "--all", "--", remote]);
        let (source, destination) = refspec.split_once(':').ok_or("Push 対象を確認できません")?;
        let commit = self.text(&["rev-parse", "--verify", source])?;
        let publish = args.contains(&"--set-upstream");
        // Keep the approved object fixed during a retry. Git needs a local branch name to set its upstream.
        let retry_spec = if publish { refspec.to_owned() } else { format!("{commit}:{destination}") };
        let retry_args: Vec<_> = args.iter().map(|arg| if *arg == refspec { retry_spec.as_str() } else { *arg }).collect();

        let first = match self.push_once(remote, args, refspec, cancel, progress) {
            Err(error) => error,
            sent => return sent,
        };
        let mut last = None;
        let failed = |last: Option<String>| match last {
            None => first.clone(),
            Some(last) => format!("{first}\n\nPush の再試行に失敗しました\n{last}"),
        };
        for attempt in 1..NETWORK_ATTEMPTS {
            if !is_transient_network_failure(last.as_deref().unwrap_or(&first)) || !wait_before_retry(attempt, cancel) {
                return Err(failed(last));
            }
            match self.remote_push_state(remote, &push_urls, source, destination, &commit, cancel) {
                Some(RemoteBranch::Contains) if !publish => return Ok(PushResult::Sent),
                Some(_) => {}
                None => return Err(failed(last)),
            }
            last = Some(match self.push_once(remote, &retry_args, &retry_spec, cancel, progress) {
                Ok(PushResult::Sent) => return Ok(PushResult::Sent),
                Ok(PushResult::NeedsPull(error)) | Err(error) => error,
            });
        }
        Err(failed(last))
    }

    /// Whether repeating an interrupted push can only add the approved commit to the remote branch.
    fn remote_push_state(
        &self,
        remote: &str,
        push_urls: &Result<String>,
        source: &str,
        destination: &str,
        commit: &str,
        cancel: &AtomicBool,
    ) -> Option<RemoteBranch> {
        let push_url = push_urls.as_ref().ok()?;
        if push_url.lines().count() != 1
            || self.text(&["remote", "get-url", "--", remote]).as_deref() != Ok(push_url.as_str())
        {
            return None;
        }
        let advertised = decode(&self.network(&["ls-remote", "--refs", "--", remote, destination], cancel).ok()?);
        if self.text(&["remote", "get-url", "--push", "--all", "--", remote]).as_deref() != Ok(push_url.as_str())
            || self.text(&["rev-parse", "--verify", source]).as_deref() != Ok(commit)
        {
            return None;
        }
        let advertised = advertised.trim_end();
        if advertised.is_empty() {
            return Some(RemoteBranch::Absent);
        }
        let (remote_commit, remote_ref) = advertised.split_once('\t')?;
        if remote_ref != destination {
            return None;
        }
        if remote_commit == commit {
            return Some(RemoteBranch::Contains);
        }
        self.read(&["merge-base", "--is-ancestor", remote_commit, commit]).ok()?;
        Some(RemoteBranch::Behind)
    }

    fn push_once(
        &self,
        remote: &str,
        args: &[&str],
        refspec: &str,
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
    ) -> Result<PushResult> {
        let mut subcommand = vec!["-c", "push.followTags=false"];
        if self.github_push_uses_default_http_version(remote) {
            // GitHub accepts Git's chunked uploads over HTTP/1.1.
            subcommand.extend(["-c", "http.https://github.com/.version=HTTP/1.1"]);
        }
        subcommand.extend(["push", "--porcelain"]);

        let mut result = PushResult::Sent;
        self.network_output(
            &subcommand,
            args, cancel, progress,
            |output, status, stderr| {
                let needs_pull = status.code() == Some(1) && decode(&output).lines().any(|line| {
                    let mut fields = line.split('\t');
                    fields.next() == Some("!") && fields.next() == Some(refspec)
                        && matches!(fields.next(), Some("[rejected] (fetch first)" | "[rejected] (non-fast-forward)"))
                });
                if needs_pull {
                    result = PushResult::NeedsPull(failure_message(status, stderr, &output));
                    Ok(Vec::new())
                } else {
                    command_failure(output, status, stderr)
                }
            },
        )?;
        Ok(result)
    }

    fn github_push_uses_default_http_version(&self, remote: &str) -> bool {
        let Ok(push_urls) = self.text(&["remote", "get-url", "--push", "--all", "--", remote]) else {
            return false;
        };
        let mut github_https = false;
        for push_url in push_urls.lines() {
            let Ok(mut url) = url::Url::parse(push_url) else { continue; };
            if url.scheme() != "https" || url.host_str() != Some("github.com") || url.port().is_some() {
                continue;
            }
            github_https = true;
            // Git matches the username but ignores the password when looking up a URL setting.
            let _ = url.set_password(None);
            let version = self.run(
                &["config", "--null", "--get-urlmatch", "http.version", url.as_str()],
                None, true, &[0, 1],
            );
            if !version.is_ok_and(|value| value.is_empty()) {
                return false;
            }
        }
        github_https
    }

    fn network_output(
        &self,
        subcommand: &[&str],
        args: &[&str],
        cancel: &AtomicBool,
        progress: Option<ProgressReporter<'_>>,
        on_failure: impl FnOnce(Vec<u8>, ExitStatus, &[u8]) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Git 操作をキャンセルしました".into());
        }
        let ticket = network_ticket()?;
        let options = NETWORK_AUTH.get().map(|options| options()).unwrap_or_default();
        let mut command: Vec<&str> = options.iter().map(String::as_str).collect();
        command.extend_from_slice(subcommand);
        command.extend_from_slice(args);
        // Progress keeps Git writing while data moves, which tells a slow transfer from a stalled one.
        if let Some(index) = command_index(&command[options.len()..]).map(|index| index + options.len())
            .filter(|&index| matches!(command[index], "fetch" | "push" | "clone"))
        {
            command.insert(index + 1, "--progress");
        }
        self.output_with_failure(
            &command,
            Execution {
                input: None,
                env: &[],
                read_only: false,
                accepted: &[0],
                cancel: Some(cancel),
                progress,
                network: Some(ticket),
            },
            on_failure,
        )
    }

    fn run(
        &self,
        args: &[&str],
        input: Option<&[u8]>,
        read_only: bool,
        accepted: &[i32],
    ) -> Result<Vec<u8>> {
        self.output(
            args,
            Execution {
                input,
                env: &[],
                read_only,
                accepted,
                cancel: None,
                progress: None,
                network: None,
            },
        )
    }

    fn output(&self, args: &[&str], execution: Execution<'_>) -> Result<Vec<u8>> {
        self.output_with_failure(args, execution, command_failure)
    }

    fn output_with_failure(
        &self,
        args: &[&str],
        execution: Execution<'_>,
        on_failure: impl FnOnce(Vec<u8>, ExitStatus, &[u8]) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.collect(
            args,
            execution,
            |stdout| {
                let (bytes, truncated) = read_bounded(stdout, 32 * 1024 * 1024)?;
                Ok((bytes, truncated, false))
            },
            on_failure,
        )
    }

    pub fn scan_records(
        &self,
        args: &[&str],
        mut visit: impl FnMut(&[u8]) -> bool + Send,
    ) -> Result<()> {
        self.collect(
            args,
            Execution {
                input: None,
                env: &[],
                read_only: true,
                accepted: &[0],
                cancel: None,
                progress: None,
                network: None,
            },
            move |stdout| {
                let mut reader = BufReader::new(stdout);
                let mut record = Vec::new();
                loop {
                    record.clear();
                    for _ in 0..6 {
                        if reader
                            .by_ref()
                            .take(8 * 1024 * 1024)
                            .read_until(0, &mut record)?
                            == 0
                        {
                            return Ok(((), false, false));
                        }
                        if record.last() != Some(&0) {
                            // Drain oversized input so Git can exit and report a controlled error.
                            std::io::copy(&mut reader, &mut std::io::sink())?;
                            return Ok(((), true, false));
                        }
                    }
                    if !visit(&record) {
                        return Ok(((), false, true));
                    }
                }
            },
            |(), status, stderr| Err(failure_message(status, stderr, &[])),
        )
    }

    fn command(&self, args: &[&str], env: &[(&str, String)], read_only: bool, piped_input: bool) -> Command {
        let mut command = Command::new(executable());
        command
            .current_dir(&self.cwd)
            .args([
                "--no-pager",
                "--literal-pathspecs",
                "-c",
                "color.ui=false",
                "-c",
                "core.quotePath=false",
            ])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .env("GIT_SEQUENCE_EDITOR", "true")
            .env("GIT_OPTIONAL_LOCKS", if read_only { "0" } else { "1" })
            .env("LC_ALL", "C")
            .stdin(if piped_input { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in [
            "GIT_DIR",
            "GIT_COMMON_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_NAMESPACE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_PREFIX",
        ] {
            command.env_remove(key);
        }
        if let Some(index) = &self.index {
            command.env("GIT_INDEX_FILE", index);
        }
        command.envs(env.iter().map(|(key, value)| (key, value)));
        if !network_enabled() {
            command
                .env("GIT_NO_LAZY_FETCH", "1")
                .env("GIT_ALLOW_PROTOCOL", "file")
                .env("GIT_LFS_SKIP_SMUDGE", "1");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        command
    }

    /// Starts one Git process that answers requests line by line, such as
    /// `cat-file --batch` or `hash-object --stdin-paths`, instead of one process per object.
    pub(crate) fn session(&self, args: &[&str], read_only: bool) -> Result<Session> {
        let mut child = self.command(args, &[], read_only, true).spawn().map_err(spawn_failure)?;
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let stderr = child.stderr.take().unwrap();
        let errors = thread::spawn(move || read_bounded(stderr, STDERR_LIMIT as u64).map(|(bytes, _)| bytes).unwrap_or_default());
        Ok(Session { child, stdin, stdout, errors: Some(errors) })
    }

    fn collect<T: Send>(
        &self,
        args: &[&str],
        execution: Execution<'_>,
        read: impl FnOnce(ChildStdout) -> std::io::Result<(T, bool, bool)> + Send,
        on_failure: impl FnOnce(T, ExitStatus, &[u8]) -> Result<T>,
    ) -> Result<T> {
        let Execution {
            input,
            env,
            read_only,
            accepted,
            cancel,
            progress,
            network,
        } = execution;
        if network.is_some_and(|ticket| !network_active(ticket)) {
            return Err(NETWORK_DISABLED.into());
        }
        let mut command = self.command(args, env, read_only, input.is_some());
        let mut child = command.spawn().map_err(spawn_failure)?;

        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let mut stdin = child.stdin.take();
        let started = Instant::now();
        // Milliseconds after `started` when Git last wrote to stderr.
        let active = AtomicU64::new(0);
        let active = &active;
        thread::scope(|scope| {
            let output = scope.spawn(move || read(stdout));
            let errors = scope.spawn(move || {
                if network.is_some() || progress.is_some() {
                    progress::read_stderr(stderr, progress, &|| {
                        active.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                    })
                } else {
                    read_bounded(stderr, STDERR_LIMIT as u64).map(|(bytes, _)| bytes)
                }
            });
            let writer = scope.spawn(move || {
                if let (Some(pipe), Some(input)) = (stdin.as_mut(), input) {
                    let _ = pipe.write_all(input);
                }
            });
            let timeout = Duration::from_secs(if cancel.is_some() { 900 } else { 120 });
            let timed_out = || if network.is_some() {
                let quiet = started.elapsed().saturating_sub(Duration::from_millis(active.load(Ordering::Relaxed)));
                (quiet > NETWORK_STALL).then_some("通信が 10 分間進まなかったため Git 操作を中断しました")
            } else {
                (started.elapsed() > timeout).then_some("Git 操作がタイムアウトしました")
            };
            let mut stopped = None;
            let status = loop {
                if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                    break status;
                }
                let offline = network.is_some_and(|ticket| !network_active(ticket));
                let expired = timed_out();
                if offline || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) || expired.is_some() {
                    stopped = Some(if offline {
                        "通信設定の変更により Git 操作を中断しました"
                    } else if let Some(message) = expired {
                        message
                    } else {
                        "Git 操作をキャンセルしました"
                    });
                    stop_child(&mut child);
                    break child.wait().map_err(|error| error.to_string())?;
                }
                thread::sleep(Duration::from_millis(5));
            };
            let (stdout, truncated, stopped_early) =
                output.join().unwrap().map_err(|error| error.to_string())?;
            let stderr = errors.join().unwrap().map_err(|error| error.to_string())?;
            writer.join().unwrap();
            if let Some(message) = stopped {
                return Err(message.into());
            }
            if !stopped_early && !status.code().is_some_and(|code| accepted.contains(&code)) {
                return on_failure(stdout, status, &stderr);
            }
            if truncated {
                return Err("Git の出力が大きすぎます\n対象を絞ってください".into());
            }
            Ok(stdout)
        })
    }
}

/// The Git command name after the leading `-c key=value` options.
fn command_index(args: &[&str]) -> Option<usize> {
    let mut index = 0;
    while args.get(index) == Some(&"-c") {
        index += 2;
    }
    (index < args.len()).then_some(index)
}

/// Remote commands that change nothing on the remote, so running them again is safe.
fn repeatable(args: &[&str]) -> bool {
    let Some(index) = command_index(args) else { return false; };
    match args[index] {
        "fetch" | "ls-remote" => true,
        "push" => args[index..].contains(&"--dry-run"),
        _ => false,
    }
}

/// A failure caused by the connection or a temporary server error, not by the request itself.
pub(crate) fn is_transient_network_failure(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    const REJECTED: [&str; 8] = [
        "authentication failed",
        "permission denied",
        "repository not found",
        "could not read username",
        "returned error: 4",
        "http 4",
        "[rejected]",
        "[remote rejected]",
    ];
    const TRANSIENT: [&str; 24] = [
        "unexpected disconnect while reading sideband packet",
        "the remote end hung up unexpectedly",
        "early eof",
        "unexpected eof",
        "rpc failed",
        "connection reset",
        "connection was reset",
        "connection timed out",
        "operation timed out",
        "connection refused",
        "ssl_error_syscall",
        "ssl_read",
        "ssl_write",
        "recv failure",
        "send failure",
        "empty reply from server",
        "http/2 stream",
        "transfer closed with outstanding read data",
        "could not resolve host",
        "network is unreachable",
        "returned error: 500",
        "returned error: 502",
        "returned error: 503",
        "returned error: 504",
    ];
    !REJECTED.iter().any(|text| error.contains(text)) && TRANSIENT.iter().any(|text| error.contains(text))
}

/// Waits longer after each dropped connection. Returns false when the user cancelled or turned
/// communication off while waiting.
fn wait_before_retry(attempt: u32, cancel: &AtomicBool) -> bool {
    let until = Instant::now() + Duration::from_secs(1 << (attempt - 1).min(4));
    while Instant::now() < until {
        if cancel.load(Ordering::Relaxed) || !network_enabled() {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    !cancel.load(Ordering::Relaxed) && network_enabled()
}

/// Runs `run` again after a dropped connection while `may_retry` allows it.
fn retry_network<T>(cancel: &AtomicBool, may_retry: impl Fn() -> bool, mut run: impl FnMut() -> Result<T>) -> Result<T> {
    let mut attempt = 1;
    loop {
        match run() {
            Err(error)
                if attempt < NETWORK_ATTEMPTS
                    && is_transient_network_failure(&error)
                    && may_retry()
                    && wait_before_retry(attempt, cancel) =>
            {
                attempt += 1;
            }
            result => return result,
        }
    }
}

fn spawn_failure(error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "Git が見つかりません\nmacOS は xcode-select --install、Windows は Git for Windows をインストールしてください".into(),
        _ => format!("Git を起動できませんでした\n{error}"),
    }
}

/// A Git process kept open for many small requests. Dropping it stops the process.
pub(crate) struct Session {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: BufReader<ChildStdout>,
    errors: Option<thread::JoinHandle<Vec<u8>>>,
}

impl Session {
    fn failure(&mut self, error: impl std::fmt::Display) -> String {
        self.stdin.take();
        stop_child(&mut self.child);
        let _ = self.child.wait();
        let stderr = self.errors.take().and_then(|errors| errors.join().ok()).unwrap_or_default();
        let details = decode(&stderr);
        let details = details.trim();
        if details.is_empty() {
            format!("Git 操作に失敗しました\n{error}")
        } else {
            format!("Git 操作に失敗しました\n{details}")
        }
    }

    pub(crate) fn send(&mut self, request: &[u8]) -> Result<()> {
        let result = match self.stdin.as_mut() {
            Some(stdin) => stdin.write_all(request).and_then(|()| stdin.flush()),
            None => Err(std::io::ErrorKind::BrokenPipe.into()),
        };
        result.map_err(|error| self.failure(error))
    }

    /// Reads one response line without its line ending.
    pub(crate) fn line(&mut self) -> Result<String> {
        let mut line = Vec::new();
        match self.stdout.read_until(b'\n', &mut line) {
            Ok(0) => Err(self.failure("Git の応答が途中で終了しました")),
            Ok(_) => {
                if line.last() == Some(&b'\n') {
                    line.pop();
                }
                Ok(decode(&line))
            }
            Err(error) => Err(self.failure(error)),
        }
    }

    pub(crate) fn bytes(&mut self, length: usize) -> Result<Vec<u8>> {
        let mut bytes = vec![0; length];
        self.stdout.read_exact(&mut bytes).map_err(|error| self.failure(error))?;
        Ok(bytes)
    }

    /// Closes the request stream and checks that Git exited successfully.
    pub(crate) fn finish(mut self) -> Result<()> {
        self.stdin.take();
        let status = self.child.wait().map_err(|error| error.to_string())?;
        let stderr = self.errors.take().and_then(|errors| errors.join().ok()).unwrap_or_default();
        if status.success() { Ok(()) } else { Err(failure_message(status, &stderr, &[])) }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.errors.is_some() {
            self.stdin.take();
            stop_child(&mut self.child);
            let _ = self.child.wait();
        }
    }
}

fn command_failure(output: Vec<u8>, status: ExitStatus, stderr: &[u8]) -> Result<Vec<u8>> {
    Err(failure_message(status, stderr, &output))
}

fn failure_message(status: ExitStatus, stderr: &[u8], stdout: &[u8]) -> String {
    let details = decode(stderr);
    let details = details.trim();
    if details.is_empty() {
        format!("Git 操作に失敗しました（{status}）\n{}", decode(stdout).trim())
    } else {
        format!("Git 操作に失敗しました\n{details}")
    }
}

fn read_bounded(mut reader: impl Read, limit: u64) -> std::io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    reader.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
    let truncated = bytes.len() > limit as usize;
    if truncated {
        std::io::copy(&mut reader, &mut std::io::sink())?;
        bytes.truncate(limit as usize);
    }
    Ok((bytes, truncated))
}

pub fn stop_child(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .status();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill.exe")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .creation_flags(0x08000000)
            .output();
    }
    let _ = child.kill();
}

/// Finds a command-line tool the way the user's shell would. Apps opened from Finder get only
/// the system PATH, so on macOS the Homebrew folders come before the system folders unless
/// PATH already lists them; `extra` folders are searched last.
pub fn find_program(name: &str, extra: &[PathBuf]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        let user = ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from);
        let system = dirs.iter().position(|dir| ["/usr/bin", "/bin"].iter().any(|path| dir == Path::new(path)));
        let missing: Vec<_> = user.into_iter().filter(|dir| !dirs.contains(dir)).collect();
        let at = system.unwrap_or(dirs.len());
        dirs.splice(at..at, missing);
        dirs.push("/usr/bin".into());
    }
    dirs.extend_from_slice(extra);
    let name = if cfg!(windows) { format!("{name}.exe") } else { name.to_owned() };
    dirs.into_iter()
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&name))
        .find(|file| file.is_file())
}

fn executable() -> OsString {
    // Every Git command uses the same program, so look it up once it has been found.
    static FOUND: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(path) = FOUND.get() {
        return path.clone().into_os_string();
    }
    let mut extra = Vec::new();
    if cfg!(windows) {
        for key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(key) {
                extra.push(PathBuf::from(base).join("Git").join("cmd"));
            }
        }
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            extra.push(PathBuf::from(base).join("Programs").join("Git").join("cmd"));
        }
    }
    match find_program("git", &extra) {
        Some(path) => FOUND.get_or_init(|| path).clone().into_os_string(),
        None => OsStr::new("git").into(),
    }
}

pub fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn pathname(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| "UTF-8 で表せないフォルダ名です".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_connections_are_retried_but_refusals_are_not() {
        for error in [
            "send-pack: unexpected disconnect while reading sideband packet\nfatal: the remote end hung up unexpectedly",
            "error: RPC failed; curl 92 HTTP/2 stream 0 was not closed cleanly: CANCEL (err 8)",
            "fatal: unable to access 'https://github.com/a/b.git/': LibreSSL SSL_read: SSL_ERROR_SYSCALL, errno 54",
            "fatal: unable to access 'https://github.com/a/b.git/': The requested URL returned error: 502",
            "fetch-pack: unexpected disconnect while reading sideband packet\nfatal: early EOF",
        ] {
            assert!(is_transient_network_failure(error), "{error}");
        }
        for error in [
            "remote: Invalid username or token.\nfatal: Authentication failed for 'https://github.com/a/b.git/'",
            "error: RPC failed; HTTP 413 curl 22 The requested URL returned error: 413\nfatal: the remote end hung up unexpectedly",
            "remote: error: GH001: Large files detected.\n ! [remote rejected] main -> main (pre-receive hook declined)",
            "remote: Repository not found.\nfatal: repository 'https://github.com/a/b.git/' not found",
            "Git 操作をキャンセルしました",
        ] {
            assert!(!is_transient_network_failure(error), "{error}");
        }
    }

    #[test]
    fn only_commands_that_leave_the_remote_unchanged_repeat_on_their_own() {
        assert!(repeatable(&["fetch", "--all"]));
        assert!(repeatable(&["ls-remote", "--refs", "--", "origin"]));
        assert!(repeatable(&["-c", "push.followTags=false", "push", "--porcelain", "--dry-run", "--", "origin", "a:b"]));
        assert!(!repeatable(&["-c", "push.followTags=false", "push", "--", "origin", "a:b"]));
        assert!(!repeatable(&["clone", "--", "url", "path"]));
        assert!(!repeatable(&["submodule", "update", "--init"]));
        assert_eq!(command_index(&["-c", "a=b", "-c", "c=d", "push"]), Some(4));
        assert_eq!(command_index(&["-c", "a=b"]), None);
    }

    #[test]
    fn waiting_for_a_retry_stops_when_cancelled() {
        let started = Instant::now();
        assert!(!wait_before_retry(3, &AtomicBool::new(true)));
        assert!(started.elapsed() < Duration::from_millis(200));
    }
}
