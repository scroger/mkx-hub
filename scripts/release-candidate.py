#!/usr/bin/env python3
"""Pass a tested Windows package between CI runs without running its contents."""
import hashlib
import io
import ipaddress
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import zipfile

CI = ".github/workflows/ci.yml"
JOBS = {"Public files only", "Formatting", "Portable crates (Linux)",
        "Dependencies (licenses, advisories)", "Windows build", "Windows installer"}
BUILD = {"Portable crates (Linux)", "Windows build", "Windows installer"}
LIMIT = 128 * 1024 * 1024
BOT = "dependabot[bot]"
CHECK_ERRORS = (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError,
                zipfile.BadZipFile, RuntimeError)


class RebuildRelease(ValueError):
    """Only a known release PR needs a package on a reuse miss."""


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def number(n):
    require(type(n) is int and n > 0, "Invalid GitHub identifier")
    return n


def commit(s):
    require(re.fullmatch("[0-9a-f]{40}", s), "Invalid commit")
    return s


def gh(endpoint):
    repo = os.environ["GITHUB_REPOSITORY"]
    return subprocess.check_output(
        ["gh", "api", f"repos/{repo}/{endpoint}"], timeout=180)


def api(endpoint):
    return json.loads(gh(endpoint))


def checksum(data):
    return hashlib.sha256(data).hexdigest()


def names(version):
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[a-z]+\.[0-9]+)?", version),
            "Invalid version")
    base = f"MKX-Hub-v{version}"
    return [base + ext for ext in (".zip", "-symbols.zip", "-ModKit.zip", "-Setup.exe")] + ["SHA256SUMS"]


def archive_updates(version):
    # The beta.2 client only understands a two-ZIP manifest.
    return version in ("1.0.0-beta.1", "1.0.0-beta.2", "1.0.0-beta.3",
                       "1.0.0-rc.1", "1.0.0-rc.2", "1.0.0-rc.3")


def public_assets(version):
    app, symbols, kit, setup, sums = names(version)
    return [setup, *([app, symbols] if archive_updates(version) else []), kit, sums]


def client_checksums(files, version):
    app, symbols, _, setup, _ = names(version)
    if archive_updates(version):
        entries = [(n, files[n]) for n in (symbols, app)]
    else:
        entries = [(setup, files[setup])]
        with zipfile.ZipFile(io.BytesIO(files[app])) as z:
            remaining = 37 * 1024 * 1024
            for name in ("MKX-Hub.exe", "MKX-Hub.asi"):
                path = f"MKX-Hub-v{version}/{name}"
                require(z.namelist().count(path) == 1, "Invalid update pair")
                item = z.getinfo(path)
                require(0 < item.file_size <= remaining, "Invalid update file size")
                remaining -= item.file_size
                entries.append((name, z.read(item)))
    return "".join(f"{checksum(data)}  {name}\n" for name, data in entries).encode()


def relay():
    # The release input lives in an Actions variable, not in the repository.
    value = os.environ.get("MKX_WB_PRIMARY", "")
    if not value and os.environ.get("GITHUB_REPOSITORY") != "scroger/mkx-hub":
        return b""  # Independent builds can offer manual entry alone.
    try:
        ip = ipaddress.IPv4Address(value)
    except ValueError:
        raise ValueError("Check the MKX_WB_PRIMARY Actions variable") from None
    require(ip.is_global and not ip.is_multicast and not ip.is_reserved
            and str(ip) == value, "The relay must be a public IPv4 address")
    return value.encode("ascii")


def identity():
    return checksum(b"MKX_WB_PRIMARY=" + relay())


def verify_app(blob, version):
    root = f"MKX-Hub-v{version}/"
    expected = {root + name for name in (
        "MKX-Hub.exe", "MKX-Hub.asi", "Ultimate-ASI-Loader.bin",
        "README.md", "README.ru.md", "LICENSE", "THIRD-PARTY.txt")}
    ip = relay()
    with zipfile.ZipFile(io.BytesIO(blob)) as archive:
        entries = archive.infolist()
        paths = archive.namelist()
        require(len(paths) == len(set(paths)) and set(paths) - {root} == expected,
                "Unexpected program ZIP contents")
        require(sum(f.file_size for f in entries) <= 39 * 1024 * 1024 and
                all(not stat.S_ISLNK(f.external_attr >> 16) and not f.flag_bits & 1
                    for f in entries), "Invalid program ZIP")
        size = 0
        for name in ("MKX-Hub.exe", "MKX-Hub.asi", "Ultimate-ASI-Loader.bin"):
            binary = archive.read(root + name)
            size += len(binary)
            require(binary.startswith(b"MZ"), "Invalid Windows binary")
            if ip and name != "Ultimate-ASI-Loader.bin":
                require(ip in binary, "Release binary missing the selected relay")
        require(size <= 37 * 1024 * 1024, "Program exceeds the update limit")


def verify_files(files, version):
    app, symbols, kit, setup, sums = names(version)
    require(set(files) == {app, symbols, kit, setup, sums}, "Unexpected release files")
    require(files[setup].startswith(b"MZ"), "Missing installer")
    require(files[sums] == client_checksums(files, version), "Checksum list mismatch")
    verify_app(files[app], version)
    with zipfile.ZipFile(io.BytesIO(files[kit])) as z:
        paths = subprocess.check_output(["git", "ls-files", "--", "mod-kit"], text=True).splitlines()
        require(paths and sorted(z.namelist()) == sorted(paths), "Unexpected ModKit contents")
        for entry in z.infolist():
            source = Path(entry.filename)
            require(entry.file_size == source.stat().st_size and z.read(entry) == source.read_bytes(),
                    "ModKit differs from source")


def read_archive(blob, digest, version):
    require(digest == "sha256:" + checksum(blob), "Artifact digest mismatch")
    with zipfile.ZipFile(io.BytesIO(blob)) as z:
        require(sorted(z.namelist()) == sorted(names(version)), "Incomplete or duplicate artifact")
        require(sum(f.file_size for f in z.infolist()) <= LIMIT and
                all(not stat.S_ISLNK(f.external_attr >> 16) and not f.flag_bits & 1
                    for f in z.infolist()), "Unsupported artifact entry")
        files = {f.filename: z.read(f) for f in z.infolist()}
    verify_files(files, version)
    return files


def release_pr(repo, author, branch, version):
    if author != repo.split("/")[0] or not branch.startswith("release/"):
        return False
    require(branch == f"release/v{version}", "Release branch and workspace version differ")
    return True


def wants_package(version):
    """Ordinary PRs test both platforms. Only our release branch or manual main builds ship."""
    if os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch":
        return os.environ["GITHUB_REF"] == "refs/heads/main"
    require(os.environ["GITHUB_EVENT_NAME"] == "pull_request", "Unexpected CI event")
    pr = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())["pull_request"]
    repo = os.environ["GITHUB_REPOSITORY"]
    return (pr["base"]["ref"] == "main" and pr["head"]["repo"]["full_name"] == repo
            and release_pr(repo, pr["user"]["login"], pr["head"]["ref"], version))


def tested_run(repo, head, events, pr=None, *, tests_only=False):
    """Select the most recent attempt for this exact source and workflow."""
    runs = api(f"actions/workflows/ci.yml/runs?head_sha={commit(head)}&per_page=100")
    eligible = [r for r in runs["workflow_runs"] if r["event"] in events and
                (pr is not None or r["head_branch"] == "main")]
    require(eligible, "No matching CI run")
    run = max(eligible, key=lambda x: number(x["id"]))
    run_id = number(run["id"])
    attempt = number(run["run_attempt"])
    require(run["path"] == CI and run["head_sha"] == head and run["status"] == "completed"
            and run["conclusion"] == "success", "CI is not green for this source")
    for field in ("head_repository", "repository"):
        require(run[field]["full_name"] == repo and
                run[field]["id"] == int(os.environ["GITHUB_REPOSITORY_ID"]), "Foreign build")
    if pr is not None:
        owner = repo.split("/")[0]
        # A same-repository Dependabot run can prove checks only, never supply binaries.
        author = pr["author"]
        require((author == owner or (tests_only and author == BOT))
                and run["actor"]["login"] == author
                and run["triggering_actor"]["login"] in (author, owner),
                "Recheck contributions on protected main")
        # GitHub can clear pull_requests after the head branch is deleted.
        # The run title records the event's merge SHA and PR before that.
        require(run["head_branch"] == pr["head_ref"], "Different PR branch")
        if run["pull_requests"]:
            require(any(p["number"] == pr["number"] and p["head"]["sha"] == head
                        and p["base"]["sha"] == pr["base_sha"] for p in run["pull_requests"]),
                    "Wrong PR or base")
    jobs = api(f"actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100")["jobs"]
    results = {j["name"]: j["conclusion"] for j in jobs}
    require(len(jobs) == len(results) and set(results) == JOBS, "Incomplete CI attempt")
    skipped = {k for k, v in results.items() if v == "skipped"}
    if tests_only:
        require(pr is not None and skipped == {"Windows installer"}, "Missing PR tests")
        for job in jobs:
            if job["name"] in ("Windows build", "Portable crates (Linux)"):
                steps = {step["name"]: step["conclusion"] for step in job["steps"]}
                require(steps.get("Check Rust") == steps.get("Test workspace") == "success",
                        "Clippy or workspace tests were not completed")
    else:
        require(not skipped or (pr is None and run["event"] == "push" and skipped == BUILD),
                "Unexpected skipped checks")
    require(all(v == "success" for k, v in results.items() if k not in skipped), "Failed CI job")
    return run, attempt, bool(skipped)


def verify_pr_tree(source, head, tree, pr):
    # The PR checkout is a synthetic merge. Squash changes the commit, not the tree.
    merged = api(f"commits/{commit(source)}")
    require(merged["sha"] == source and merged["commit"]["tree"]["sha"] == tree and
            [p["sha"] for p in merged["parents"]] == [pr["base_sha"], head],
            "Changes since PR tests")


def verify_tests(repo, head, tree, pr):
    run, _, _ = tested_run(repo, head, {"pull_request"}, pr, tests_only=True)
    match = re.fullmatch(rf"CI pull_request {pr['number']} ([0-9a-f]{{40}})", run["display_title"])
    require(match, "Unknown tested checkout")
    verify_pr_tree(match[1], head, tree, pr)
    print(f"Verified tests from PR #{pr['number']}, run {run['id']}, tree {tree}")


def package(repo, head, tree, version, pr=None):
    if pr is not None:
        require(release_pr(repo, pr["author"], pr["head_ref"], version), "Not a release PR")
    events = {"pull_request"} if pr else {"push", "workflow_dispatch"}
    run, attempt, reused = tested_run(repo, head, events, pr)
    run_id = run["id"]
    items = api(f"actions/runs/{run_id}/artifacts?per_page=100")["artifacts"]
    pattern = rf"verified-([0-9a-f]{{40}})-{attempt}-{identity()}"
    candidates = [i for i in items if re.fullmatch(pattern, i["name"])]
    require(len(candidates) == 1, "Missing or ambiguous verified package")
    item = candidates[0]
    source = item["name"].split("-")[1]
    pr_number = pr["number"] if pr else 0
    require(run["display_title"] == f"CI {run['event']} {pr_number} {source}",
            "Artifact does not match the SHA tested by Actions")
    build = item["workflow_run"]
    rid = int(os.environ["GITHUB_REPOSITORY_ID"])
    require(not item["expired"] and 0 < item["size_in_bytes"] <= LIMIT and
            build["id"] == run_id and build["head_sha"] == head and
            build["repository_id"] == build["head_repository_id"] == rid, "Wrong artifact origin")
    if pr:
        verify_pr_tree(source, head, tree, pr)
    else:
        require(source == head and api(f"commits/{source}")["commit"]["tree"]["sha"] == tree,
                "Artifact is for another main commit")
    payload = gh(f"actions/artifacts/{number(item['id'])}/zip")
    require(len(payload) == item["size_in_bytes"], "Truncated artifact")
    files = read_archive(payload, item["digest"], version)
    if reused:
        # A promoted main package must still match the original successful
        # PR run byte for byte, including the installer and the author kit.
        original, info = merged_pr(repo, head)
        require(files == package(repo, original, tree, version, info),
                "Package changed after PR verification")
    print(f"Verified run {run_id}, attempt {attempt}, commit {source}, tree {tree}, "
          f"artifact {item['id']}, {item['digest']}")
    return files


def merged_pr(repo, sha):
    info = api(f"commits/{sha}")
    require(info["sha"] == sha and len(info["parents"]) == 1, "Require a squash merge")
    parent = commit(info["parents"][0]["sha"])
    merged = [p for p in api(f"commits/{sha}/pulls") if p["merged_at"]
              and p["merge_commit_sha"] == sha and p["base"]["ref"] == "main"]
    require(len(merged) == 1, "No unique merged PR")
    pr = merged[0]
    require(pr["head"]["repo"]["full_name"] == pr["base"]["repo"]["full_name"] == repo
            and pr["user"]["login"] in (repo.split("/")[0], BOT), "External PR")
    return commit(pr["head"]["sha"]), {
        "number": number(pr["number"]), "base_sha": parent, "head_ref": pr["head"]["ref"],
        "author": pr["user"]["login"],
    }


def refs(version, sha):
    tag = api(f"git/ref/tags/v{version}")["object"]
    if tag["type"] == "tag":
        tag = api(f"git/tags/{commit(tag['sha'])}")["object"]
    require(tag["type"] == "commit" and tag["sha"] == sha
            and api("git/ref/heads/main")["object"]["sha"] == sha,
            "The main branch or tag moved")


def gate(mode, version):
    repo = os.environ["GITHUB_REPOSITORY"]
    sha = commit(os.environ["GITHUB_SHA"])
    ref = os.environ["GITHUB_REF"]
    event = os.environ["GITHUB_EVENT_NAME"]
    require(subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip() == sha,
            "Checkout mismatch")
    tree = subprocess.check_output(["git", "rev-parse", "HEAD^{tree}"], text=True).strip()
    if mode == "reuse":
        require(event == "push" and ref == "refs/heads/main", "Wrong event")
        head, pr = merged_pr(repo, sha)
        if not release_pr(repo, pr["author"], pr["head_ref"], version):
            verify_tests(repo, head, tree, pr)
            return None
        try:
            return package(repo, head, tree, version, pr)
        except CHECK_ERRORS as error:
            raise RebuildRelease("Release PR package could not be verified") from error
    require(mode == "release" and event == "push" and ref == f"refs/tags/v{version}", "Wrong tag")
    files = package(repo, sha, tree, version)
    refs(version, sha)
    return files


def output(value):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as result:
        result.write(value + "\n")


def main():
    mode, version = sys.argv[1:]
    names(version)
    if mode == "plan":
        if wants_package(version):
            output("package=true")
        return
    if mode == "sums":
        binaries = {n: (Path("dist") / n).read_bytes() for n in names(version)
                    if n.endswith("-Setup.exe") or n.endswith(".zip") and not n.endswith("-ModKit.zip")}
        sys.stdout.buffer.write(client_checksums(binaries, version))
        return
    if mode == "assets":
        for name in public_assets(version):
            print(f"dist/{name}")
        return
    if mode == "check":
        verify_files({name: (Path("dist") / name).read_bytes() for name in names(version)}, version)
        output(f"identity={identity()}")
        return
    if mode == "refs":
        refs(version, commit(os.environ["GITHUB_SHA"]))
        return
    try:
        files = gate(mode, version)
    except CHECK_ERRORS as error:
        if mode != "reuse":
            raise
        # Missing evidence always runs both test suites on main. Rebuild a
        # release only if its source was positively identified as a release PR.
        if isinstance(error, RebuildRelease):
            output("package=true")
        print(f"Rechecking main ({type(error).__name__})")
        return
    if files is None:
        require(mode == "reuse", "A tag needs a verified release package")
        output("tested=true")
        return
    out = Path(os.environ["RUNNER_TEMP"]) / "verified"
    out.mkdir(mode=0o700)
    for name in names(version):
        with (out / name).open("xb") as f:
            f.write(files[name])
    output(f"identity={identity()}\nverified=true")


if __name__ == "__main__":
    main()
