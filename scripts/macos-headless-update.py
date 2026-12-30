"""One launchd update check for the headless fork. Run as the service user."""

import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from http.client import HTTPConnection

ROOT = Path(__file__).resolve().parent
CURRENT = ROOT / "current"
CACHE = Path.home() / "Library/Caches/BeaconGatewayHeadless"
RELEASES = ROOT / "releases"
GIT = "/usr/bin/git"
MAX_LOG_BYTES = 5 * 1024 * 1024


def run(*args, cwd=ROOT, timeout=120):
    return subprocess.check_output(args, cwd=cwd, text=True, timeout=timeout).strip()


def health():
    result = run(
        CURRENT / "beacongw",
        "--data-dir",
        ROOT / "state",
        "--output",
        "json",
        "health",
        timeout=5,
    )
    pid = json.loads(result)["pid"]
    if pid <= 1 or not run("/bin/ps", "-p", str(pid), "-o", "comm=").endswith(
        "/beacongw-server"
    ):
        raise RuntimeError("unexpected service process")
    token = (ROOT / "admin.token").read_text().strip()
    conn = HTTPConnection("127.0.0.1", 45820, timeout=3)
    try:
        conn.request(
            "POST",
            "/api/ping",
            b"{}",
            {"Content-Type": "application/json", "Authorization": "Bearer " + token},
        )
        response = conn.getresponse()
        if response.status != 200:
            raise RuntimeError("administrator endpoint unavailable")
        json.load(response)
    finally:
        conn.close()
    return pid


def point_to(release):
    link = ROOT / "next"
    link.unlink(missing_ok=True)
    link.symlink_to(release)
    link.replace(CURRENT)


def wait_ready(old_pid):
    for _ in range(45):
        time.sleep(1)
        try:
            pid = health()
            if pid != old_pid:
                time.sleep(2)
                if health() == pid:
                    return
        except (OSError, subprocess.SubprocessError, ValueError, RuntimeError):
            continue
    raise RuntimeError("service failed its post-update health check")


def find_running_server_pids(exclude_pid=None):
    pids = []
    try:
        out = run("/bin/ps", "-u", str(os.geteuid()), "-o", "pid=,comm=", timeout=5)
    except (OSError, subprocess.SubprocessError):
        return pids
    for line in out.splitlines():
        parts = line.strip().split(None, 1)
        if len(parts) != 2:
            continue
        try:
            pid = int(parts[0])
        except ValueError:
            continue
        comm = parts[1].strip()
        if pid > 1 and pid != exclude_pid and comm.endswith("/beacongw-server"):
            pids.append(pid)
    return pids


def activate(release):
    previous = CURRENT.resolve(strict=True)
    old_pid = health()
    point_to(release)
    try:
        os.kill(old_pid, signal.SIGTERM)
        wait_ready(old_pid)
    except BaseException:
        point_to(previous)
        # launchd restarts a failed process. Stop a live but unhealthy build too.
        stopped = False
        try:
            pid = json.loads(
                run(
                    previous / "beacongw",
                    "--data-dir",
                    ROOT / "state",
                    "--output",
                    "json",
                    "health",
                    timeout=5,
                )
            )["pid"]
            if (
                pid > 1
                and pid != old_pid
                and run("/bin/ps", "-p", str(pid), "-o", "comm=").endswith("/beacongw-server")
            ):
                os.kill(pid, signal.SIGTERM)
                stopped = True
        except (OSError, subprocess.SubprocessError, ValueError):
            pass
        if not stopped:
            for pid in find_running_server_pids(exclude_pid=old_pid):
                try:
                    os.kill(pid, signal.SIGTERM)
                except OSError:
                    pass
        raise


def update_remote():
    repo = (ROOT / "update-repository").read_text().strip()
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_-][A-Za-z0-9_.-]*", repo):
        raise ValueError("expected a GitHub owner/repository in update-repository")
    return f"https://github.com/{repo}.git"


def update():
    current = CURRENT.resolve(strict=True)
    if current.parent != RELEASES:
        raise RuntimeError("unexpected current release location")
    if (ROOT / "pause-updates").exists():
        return "paused"
    remote = update_remote()
    target = run(GIT, "ls-remote", "--exit-code", remote, "refs/heads/main").split()[
        0
    ]
    if target == current.name:
        return "current " + target
    CACHE.mkdir(parents=True, exist_ok=True)
    source = CACHE / "source"
    if not source.exists():
        run(GIT, "init", "-q", source)
    run(GIT, "fetch", "--no-tags", remote, "refs/heads/main", cwd=source, timeout=600)
    if run(GIT, "rev-parse", "FETCH_HEAD", cwd=source) != target:
        raise RuntimeError("branch changed during fetch")
    run(GIT, "merge-base", "--is-ancestor", current.name, target, cwd=source)
    run(GIT, "checkout", "--detach", "--force", target, cwd=source)
    # Only this private build directory is reused between builds.
    os.environ.update(
        CARGO_TARGET_DIR=str(CACHE / "target"),
        CARGO_PROFILE_RELEASE_LTO="false",
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS="16",
        CARGO_BUILD_JOBS="3",
    )
    run(
        "cargo",
        "build",
        "--release",
        "--locked",
        "-p",
        "beacongw-server",
        "-p",
        "beacongw-cli",
        cwd=source,
        timeout=3600,
    )
    os.environ["BIN_DIR"] = str(CACHE / "target/release")
    for test in ("headless-smoke.py", "headless-admin-smoke.py"):
        run(sys.executable, "-I", "scripts/" + test, cwd=source, timeout=180)
    release = RELEASES / target
    if (ROOT / "pause-updates").exists():
        return "paused"
    if not release.exists():
        with tempfile.TemporaryDirectory(dir=RELEASES) as tmp:
            for name in ("beacongw-server", "beacongw"):
                shutil.copy2(CACHE / "target/release" / name, tmp)
            os.symlink("beacongw", Path(tmp) / "beacongw-cli")
            Path(tmp).rename(release)
    activate(release)
    for path in RELEASES.iterdir():
        if (
            path not in (release, current)
            and len(path.name) == 40
            and all(c in "0123456789abcdef" for c in path.name)
        ):
            shutil.rmtree(path)
    return "installed " + target


def open_log(log_path):
    try:
        if log_path.exists() and log_path.stat().st_size > MAX_LOG_BYTES:
            log_path.replace(log_path.with_suffix(".log.1"))
    except OSError:
        pass
    return log_path.open("a")


if __name__ == "__main__":
    if os.geteuid() == 0 or not CURRENT.is_symlink():
        raise SystemExit("Run as the service user from an installed release directory")
    os.umask(0o077)
    cargo_bin = str(Path.home() / ".cargo/bin")
    current_path = os.environ.get("PATH", "")
    path_parts = [p for p in current_path.split(os.pathsep) if p]
    if cargo_bin not in path_parts:
        os.environ["PATH"] = (
            cargo_bin + os.pathsep + current_path if current_path else cargo_bin
        )
    os.environ.update(GIT_TERMINAL_PROMPT="0", GIT_CONFIG_GLOBAL="/dev/null")
    with (ROOT / "update.lock").open("a+") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise SystemExit(0)
        with open_log(ROOT / "update.log") as log:
            os.dup2(log.fileno(), 2)
            print(time.strftime("%Y-%m-%d %H:%M:%S %Z"), file=log, flush=True)
            print(update(), file=log)
