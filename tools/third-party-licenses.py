#!/usr/bin/env python3
"""실행 파일에 들어가는 Rust 라이브러리의 저작권 표시와 라이선스를 모아 THIRD-PARTY-LICENSES.txt를 만든다.

의존성(Cargo.lock)을 바꾸면 다시 실행한다. 지금 의존성과 맞는지는 tests/licenses.rs가 본다.

  cargo install --locked --features cli cargo-about@0.9.3   # 처음 1번
  tools/third-party-licenses.py

cargo-about가 라이브러리에서 라이선스 파일을 알아보지 못하면 저작권자가 빈칸인 표준 문구를 준다. 그때는 라이브러리에 든 파일을 직접
읽어 넣는다. 파일이 없으면 저작권 줄이 필요 없는 Apache-2.0을 고른다. 그래도 빈칸이 남거나 허용하지 않은 라이선스(tools/about.toml)가
있으면 실패한다.
"""
import collections
import hashlib
import json
import pathlib
import re
import subprocess
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"
BLANK = re.compile(r"<year>|<copyright holders>|\[year\]", re.I)
FILE = re.compile(r"^((un)?licen[sc]e|copying)", re.I)
HEAD = """Third-party licenses

The k8slab executables contain the Rust crates listed here. This file holds their copyright notices and license texts.
Where a crate offers a choice of licenses, k8slab uses the one shown here. Some crates are used only while building or only
on one operating system.

The notices for the Rust standard library are in RUST-STD-COPYRIGHT.html in each release archive. The notice for Vagrant is
in THIRD-PARTY-NOTICES.md.
"""


def run(*args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8").stdout


def digest():
    """Cargo.lock에 있는 외부 라이브러리의 이름과 버전. tests/licenses.rs와 같은 방법으로 계산한다"""
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    deps = sorted(f"{p['name']} {p['version']}" for p in lock["package"] if "source" in p)
    return hashlib.sha256("\n".join(deps).encode()).hexdigest()


def own_texts(crate_dir):
    """라이브러리에 든 라이선스 파일. MIT 파일이 따로 있으면 그것만 고른다"""
    files = sorted(f for f in crate_dir.iterdir() if f.is_file() and FILE.match(f.name))
    mit = [f for f in files if "mit" in f.name.lower()]
    return [f.read_text(encoding="utf-8", errors="replace") for f in mit or files]


def main():
    about = json.loads(run("cargo", "about", "generate", "-c", "tools/about.toml", "--format", "json"))
    meta = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked"))
    dirs = {(p["name"], p["version"]): (pathlib.Path(p["manifest_path"]).parent, p["license"] or "") for p in meta["packages"]}
    texts = collections.defaultdict(set)  # (라이선스, 문구) -> 라이브러리
    apache = next(lic["text"] for lic in about["licenses"] if lic["id"] == "Apache-2.0" and not lic["source_path"])
    for lic in about["licenses"]:
        for used in lic["used_by"]:
            name, version = used["crate"]["name"], used["crate"]["version"]
            if name == "k8slab":
                continue
            crate_dir, expr = dirs[name, version]
            found = [(lic["id"], lic["text"])]
            if BLANK.search(lic["text"]) and lic["id"] != "Apache-2.0":
                found = [(lic["id"], t) for t in own_texts(crate_dir)]
                if not found and "Apache-2.0" in expr:
                    found = [("Apache-2.0", apache)]
            if not found:
                sys.exit(f"{name} {version}: no license file, and {expr} needs a copyright line")
            for kind, text in found:
                text = "\n".join(line.rstrip() for line in text.strip().splitlines())
                texts[kind, text].add(f"{name} {version}")
    for (kind, text), crates in texts.items():
        if kind != "Apache-2.0" and (BLANK.search(text) or "copyright" not in text.lower()) and kind != "CDLA-Permissive-2.0":
            sys.exit(f"{kind} text without a copyright line: {', '.join(sorted(crates))}")
    kinds = collections.defaultdict(set)
    for (kind, _), crates in texts.items():
        for c in crates:
            kinds[c].add(kind)
    rule = "-" * 80
    out = [HEAD, f"Crates ({len(kinds)})", ""]
    out += [f"  {c}  ({' and '.join(sorted(k))})" for c, k in sorted(kinds.items())]
    for (kind, text), crates in sorted(texts.items(), key=lambda x: (x[0][0], sorted(x[1])[0], x[0][1])):
        out += ["", rule, kind, ", ".join(sorted(crates)), rule, "", text]
    out += ["", rule, f"Made by tools/third-party-licenses.py. Dependencies in Cargo.lock: {digest()}", ""]
    OUT.write_text("\n".join(out), encoding="utf-8", newline="\n")
    print(f"{OUT.name}: {len(kinds)} crates, {len(texts)} texts, {OUT.stat().st_size // 1024} KB")


if __name__ == "__main__":
    main()
