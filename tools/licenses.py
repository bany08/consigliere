"""Collects the licence texts of all libraries in one file, for the downloads.

Usage: python3 tools/licenses.py OUTPUT   (run in the folder with Cargo.toml)
"""
import json
import pathlib
import re
import subprocess
import sys

NAMES = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense|ofl|ufl)", re.I)
CODE = {".rs", ".py", ".toml", ".js", ".sh", ".c", ".h", ".html", ".json"}

meta = json.loads(subprocess.run(["cargo", "metadata", "--locked", "--format-version", "1"], check=True, stdout=subprocess.PIPE).stdout)
overview = []
texts = {}
for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if p["source"] is None:
        continue  # the program itself
    name = f"{p['name']} {p['version']}"
    overview.append(f"{name}: {p['license'] or 'see text'}  {p['repository'] or ''}".rstrip())
    root = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(root.rglob("*")) if f.is_file() and NAMES.search(f.name) and f.suffix.lower() not in CODE]
    for f in files:
        text = f.read_text("utf-8", "replace").strip()
        if text:
            users = texts.setdefault(text, [])
            if name not in users:
                users.append(name)

line = "=" * 78
with open(sys.argv[1], "w", encoding="utf-8") as out:
    out.write("Consigliere uses the following libraries (some only on certain systems).\n")
    out.write("Their source code is available at the addresses given and at https://crates.io.\n\n")
    out.write("\n".join(overview) + "\n")
    for text, users in texts.items():
        out.write(f"\n{line}\n{', '.join(users)}\n{line}\n\n{text}\n")
print(f"{len(overview)} libraries, {len(texts)} different texts")
