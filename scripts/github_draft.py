"""Upload a complete verified release to a new or resumable draft. Never publish."""

import argparse
import http.client
import json
import os
from pathlib import Path
import re
from urllib.parse import quote

import release
from package import check, sha256


class GitHub:
    """Only the two GitHub.com REST hosts may receive the workflow token."""

    def __init__(self, repository, token):
        check(re.fullmatch(r"[\w.-]+/[\w.-]+", repository) and token, "Missing GitHub repository or token")
        self.root = f"/repos/{repository}"
        self.token = token

    def __call__(self, path, *, fields=None, asset=None):
        headers = {"Authorization": "Bearer " + self.token, "User-Agent": "gitik-release",
                   "Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28"}
        method, host, body = "GET", "api.github.com", None
        if fields is not None:
            method = "POST"
            headers["Content-Type"] = "application/json"
            body = json.dumps(fields).encode()
        elif asset is not None:
            method, host = "POST", "uploads.github.com"
            headers["Content-Type"] = "application/octet-stream"
            headers["Content-Length"] = str(asset.stat().st_size)
            body = asset.open("rb")
        connection = http.client.HTTPSConnection(host, timeout=180)
        try:
            connection.request(method, self.root + path, body=body, headers=headers)
            response = connection.getresponse()
            data = response.read()
            if response.status not in (200, 201):
                raise RuntimeError(f"GitHub {method} {path} failed (HTTP {response.status}). Check the draft before retrying.")
            return json.loads(data)
        finally:
            connection.close()
            if asset is not None:
                body.close()


def check_tag(api, tag, commit):
    obj = api("/git/ref/tags/" + quote(tag, safe=""))["object"]
    if obj["type"] == "tag":
        obj = api("/git/tags/" + obj["sha"])["object"]
    check(obj["type"] == "commit" and obj["sha"] == commit, "Tag no longer points at this build")


def find_release(api, tag):
    matches = []
    page = 1
    while True:
        items = api(f"/releases?per_page=100&page={page}")
        matches.extend(item for item in items if item["tag_name"] == tag)
        if len(items) < 100:
            break
        page += 1
    check(len(matches) <= 1, f"Multiple releases for {tag}. Inspect them manually.")
    return matches[0] if matches else None


def sync_draft(api, tag, commit, notes, files):
    check_tag(api, tag, commit)
    marker = f"<!-- gitik-source {commit} -->"
    existing = find_release(api, tag)
    if existing is None:
        existing = api("/releases", fields={
            "tag_name": tag, "target_commitish": commit, "name": "Gitik " + tag[1:],
            "body": notes.rstrip() + "\n\n" + marker, "draft": True, "prerelease": "-" in tag,
        })
    path = "/releases/" + str(existing["id"])

    def guard(draft):
        check(draft["tag_name"] == tag and draft["draft"] is True and draft["prerelease"] is ("-" in tag)
              and marker in (draft["body"] or ""), "Refusing a public, unrelated or manually created release")

    guard(existing)
    desired = {p.name: (p.stat().st_size, "sha256:" + sha256(p)) for p in files}

    def present():
        uploaded = api(path + "/assets?per_page=100")
        check(len(uploaded) <= len(desired) < 100, "Unexpected draft asset count")
        for item in uploaded:
            name = item["name"]
            check(item["state"] == "uploaded" and name in desired
                  and desired[name] == (item["size"], item.get("digest")),
                  f"Unexpected or different asset {name}. Inspect the draft. No files were overwritten.")
        return {item["name"] for item in uploaded}

    ready = present()
    for file in files:
        if file.name not in ready:
            guard(api(path))
            api(path + "/assets?name=" + quote(file.name, safe=""), asset=file)
    check_tag(api, tag, commit)
    guard(api(path))
    check(present() == desired.keys(), "Missing assets in draft")
    return existing["html_url"]


def main(folder):
    env = os.environ
    check(env.get("GITHUB_EVENT_NAME") == "push" and env.get("GITHUB_REF_TYPE") == "tag",
          "Only a tag push can prepare a draft")
    tag = env["GITHUB_REF_NAME"]
    notes = release.check_version(tag)
    files = release.verify(folder)
    commit = release.revision()
    check(commit == env["GITHUB_SHA"], "The checked out revision differs from the triggering commit")
    api = GitHub(env["GITHUB_REPOSITORY"], env["GH_TOKEN"])
    url = sync_draft(api, tag, commit, notes, files)
    print(f"Verified {len(files)} assets in draft {url}")
    with open(env["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as report:
        report.write(f"[Review Gitik {release.VERSION} draft]({url}) · {len(files)} verified files · {commit}\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    main(parser.parse_args().folder)
