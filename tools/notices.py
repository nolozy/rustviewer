"""Writes THIRD-PARTY-NOTICES.txt: the licenses of every crate linked into RustViewer.exe.
usage: py tools/notices.py   (cargo must be on PATH: . .\\env.ps1)"""
import json, os, re, subprocess, sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
if len(sys.argv) > 1:
    meta = json.load(open(sys.argv[1], encoding="utf-8-sig"))
else:
    out = subprocess.run(["cargo", "metadata", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-gnullvm"],
                         cwd=ROOT, capture_output=True, check=True).stdout
    meta = json.loads(out)

pkgs = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = meta["resolve"]["root"]
seen, todo = set(), [root]
while todo:
    i = todo.pop()
    if i in seen:
        continue
    seen.add(i)
    if any("proc-macro" in t["kind"] for t in pkgs[i]["targets"]):
        continue  # runs at build time only
    for d in nodes[i]["deps"]:
        if any(k["kind"] is None for k in d["dep_kinds"]):
            todo.append(d["pkg"])
seen.discard(root)
crates = sorted((pkgs[i] for i in seen if not any("proc-macro" in t["kind"] for t in pkgs[i]["targets"])),
                key=lambda p: (p["name"], p["version"]))

texts, missing = {}, []
for p in crates:
    d = os.path.dirname(p["manifest_path"])
    found = [f for f in sorted(os.listdir(d)) if re.match(r"(?i)(licen[sc]e|copying|copyright|notice|unlicense)", f) and os.path.isfile(os.path.join(d, f))]
    if not found:
        missing.append(p)
    for f in found:
        t = open(os.path.join(d, f), encoding="utf-8", errors="replace").read().replace("\r\n", "\n").strip()
        key = re.sub(r"\s+", " ", t)
        texts.setdefault(key, (t, []))[1].append(f"{p['name']} {p['version']}")

L = ["RustViewer includes the following open source software.", "",
     "Rust standard library (MIT OR Apache-2.0): Copyright (c) The Rust Project Contributors, https://github.com/rust-lang/rust",
     "LLVM libunwind / compiler-rt (Apache-2.0 WITH LLVM-exception): https://llvm.org/LICENSE.txt",
     "mingw-w64 runtime (public domain / ZPL-2.1 and others): https://www.mingw-w64.org/", ""]
for p in crates:
    L.append(f"- {p['name']} {p['version']}  ({p['license'] or 'see license file'})  {p['repository'] or ''}".rstrip())
if missing:
    L += ["", "The packages below ship no license file; their license and authors as declared by the package.",
          "Where Apache-2.0 is offered, RustViewer uses it; its text is included below."]
    for p in missing:
        L.append(f"- {p['name']} {p['version']}: {p['license']}; {', '.join(p['authors']) or 'authors: see repository'}")
for t, users in texts.values():
    L += ["", "=" * 78, "Applies to: " + ", ".join(users), "=" * 78, "", t]
open(os.path.join(ROOT, "THIRD-PARTY-NOTICES.txt"), "w", encoding="utf-8", newline="\n").write("\n".join(L) + "\n")
print(len(crates), "crates,", len(texts), "license texts,", len(missing), "without a file")
print(sorted({p["license"] for p in crates}, key=str))
print([f"{p['name']}: {p['license']}" for p in missing])
