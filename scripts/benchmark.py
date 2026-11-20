"""Measure a locally built Gitrin release using disposable Git worktrees."""

import argparse
import os
import pathlib
import platform
import statistics
import subprocess
import tempfile
import time


def git(path, *args, data=None):
    return subprocess.check_output(["git", "--no-pager", "-C", str(path), *args], input=data)


def fixture(root):
    main = root / "main"
    main.mkdir()
    git(main, "init", "-q", "-b", "main")
    git(main, "config", "user.name", "Gitrin benchmark")
    git(main, "config", "user.email", "benchmark@example.invalid")
    git(main, "config", "commit.gpgsign", "false")
    # fast-import is much faster than starting Git once for each commit.
    stream = bytearray()
    for index in range(100_000):
        title = f"Fixture commit {index}".encode()
        stream.extend(f"commit refs/heads/main\ncommitter Gitrin <benchmark@example.invalid> {1700000000 + index} +0000\ndata {len(title)}\n".encode())
        stream.extend(title)
        stream.extend(b"\n")
        if index == 0:
            stream.extend(b"M 100644 inline sample.txt\ndata 9\noriginal\n")
        stream.extend(b"\n")
    git(main, "fast-import", "--quiet", data=bytes(stream))
    git(main, "reset", "--hard", "HEAD")
    (main / "sample.txt").write_text("changed\n", encoding="utf-8")
    for index in range(4):
        branch = f"worktree-{index + 1}"
        git(main, "worktree", "add", "-q", "-b", branch, str(root / branch))
    return main


def processes():
    if platform.system() == "Windows":
        output = subprocess.check_output([
            "powershell", "-NoProfile", "-Command",
            "Get-CimInstance Win32_Process | ForEach-Object { "
            "'{0} {1} {2} {3} {4}' -f $_.ProcessId,$_.ParentProcessId,"
            "([int64]$_.WorkingSetSize / 1024),"
            "(([int64]$_.KernelModeTime + [int64]$_.UserModeTime) / 10000000),$_.Name }",
        ], text=True)
        return {int(pid): (int(parent), float(rss), float(cpu), name)
                for pid, parent, rss, cpu, name in (line.split(maxsplit=4) for line in output.splitlines() if line.strip())}
    output = subprocess.check_output(["ps", "-axo", "pid=,ppid=,rss=,time=,comm="], text=True)
    table = {}
    for line in output.splitlines():
        pid, parent, rss, elapsed, name = line.split(maxsplit=4)
        cpu = 0.0
        for part in elapsed.split(":"):
            cpu = cpu * 60 + float(part)
        table[int(pid)] = (int(parent), int(rss), cpu, name)
    return table


def group(table, root, before):
    result = {root}
    pending = [root]
    children = {}
    for pid, (parent, _, _, _) in table.items():
        children.setdefault(parent, []).append(pid)
        # WKWebView's auxiliary processes are launched by launchd on macOS.
        if platform.system() == "Darwin" and pid not in before and "com.apple.WebKit." in table[pid][3]:
            result.add(pid)
            pending.append(pid)
    while pending:
        for child in children.get(pending.pop(), []):
            if child not in result:
                result.add(child)
                pending.append(child)
    return {pid: table[pid] for pid in result if pid in table}


def measure(binary, repos, output, graph=False):
    before = processes()
    env = {**os.environ, "GITRIN_BENCHMARK_FILE": str(output)}
    if graph:
        env["GITRIN_BENCHMARK_GRAPH"] = "1"
    app = subprocess.Popen([str(binary), *(str(repo) for repo in repos)], env=env)
    try:
        milestone = "graph" if graph else "changes"
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline and app.poll() is None:
            lines = output.read_text().splitlines(keepends=True) if output.exists() else []
            records = [line.split() for line in lines if line.endswith("\n")]
            times = [int(fields[2]) for fields in records
                     if len(fields) == 3 and fields[1] == milestone and fields[2].isdigit()]
            if len(times) == len(repos):
                break
            time.sleep(0.05)
        else:
            raise RuntimeError(f"{milestone} did not render within 30 s")
        time.sleep(2)
        first = group(processes(), app.pid, before)
        started = time.monotonic()
        time.sleep(5)
        last = group(processes(), app.pid, before)
        used = sum(max(0, last[pid][2] - first[pid][2]) for pid in first.keys() & last.keys())
        rss = sum(row[1] for row in last.values()) / 1024
        cpu = 100 * used / (time.monotonic() - started)
        print(f"{len(repos)} window(s), {milestone}: median {statistics.median(times):g} ms; all {max(times)} ms; "
              f"RSS {rss:.1f} MiB; idle CPU {cpu:.2f}%; {len(last)} processes", flush=True)
    finally:
        app.terminate()
        app.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=pathlib.Path)
    options = parser.parse_args()
    binary = options.binary.resolve(strict=True)
    installed = next((parent for parent in binary.parents if parent.suffix == ".app"), binary)
    size = sum(path.stat().st_size for path in installed.rglob("*") if path.is_file()) if installed.is_dir() else installed.stat().st_size
    print(f"Installed payload {size / (1024 * 1024):.2f} MiB", flush=True)
    with tempfile.TemporaryDirectory(prefix="gitrin-benchmark-") as temporary:
        root = pathlib.Path(temporary)
        main = fixture(root)
        repos = [main, *(root / f"worktree-{index}" for index in range(1, 5))]
        measure(binary, repos[:1], root / "one.log")
        measure(binary, repos, root / "five.log")
        measure(binary, repos[:1], root / "graph.log", graph=True)


if __name__ == "__main__":
    main()
