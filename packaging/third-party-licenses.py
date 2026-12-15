#!/usr/bin/env python3
"""Writes the third-party licence notices of one program, and guards the
project's licence rule.

    python3 packaging/third-party-licenses.py --package wristband \
        --target aarch64-apple-darwin > THIRD-PARTY-LICENSES.txt

It asks cargo which packages are compiled into the program for that target
(its dependencies and theirs; not what only tests, build scripts or
procedural macros use), and prints each one's name, version, licence and
source, followed by the licence texts found in the package.

The rule (docs/product/decided.md D-48, D-111): everything compiled in is
MIT, Apache-2.0 or BSD, plus the short list of named exceptions below. A
package outside the rule makes the script fail with its name, so a new
dependency cannot slip in unseen. `--check` only checks and prints nothing
else.

Needs python3 and cargo, nothing more.
"""

import argparse
import json
import os
import re
import subprocess
import sys

# Licences the rule allows for anything compiled into a shipped program.
ALLOWED = {
    "MIT",
    "MIT-0",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "0BSD",
}

# Packages allowed under another licence, each by a decision of the owner.
# The value is the licence expression the package must still have.
EXCEPTIONS = {
    # D-111: used unchanged; MPL-2.0 binds only that package's own files.
    "option-ext": "MPL-2.0",
}

LICENCE_FILE = re.compile(r"^(licen[sc]e|copying|notice|unlicense)", re.IGNORECASE)


def compiled_in(package, target):
    """The packages linked into `package` for `target`: its normal
    dependencies and theirs, without build and dev dependencies and without
    procedural macros (they run in the compiler and are not linked in).

    The list comes from `cargo tree`, which knows which features a normal
    build turns on. (`cargo metadata` alone also counts what only a test
    feature pulls in.) `cargo metadata` then gives each package's licence,
    source and folder."""
    command = ["cargo", "tree", "--locked", "-p", package, "-e", "normal,no-proc-macro",
               "--prefix", "none", "--no-dedupe", "--format", "{p}"]
    if target:
        command += ["--target", target]
    linked = set()
    for line in subprocess.check_output(command, text=True).splitlines():
        found = re.match(r"(\S+) v(\S+)", line)
        if found:
            linked.add((found.group(1), found.group(2)))
    if not linked:
        sys.exit(f"third-party-licenses: cargo names nothing compiled into {package}")

    # --filter-platform keeps cargo from fetching other systems' packages.
    command = ["cargo", "metadata", "--format-version", "1", "--locked"]
    if target:
        command += ["--filter-platform", target]
    meta = json.loads(subprocess.check_output(command))
    packages = [p for p in meta["packages"] if (p["name"], p["version"]) in linked and p["source"] is not None]
    missing = linked - {(p["name"], p["version"]) for p in meta["packages"]}
    if missing:
        sys.exit(f"third-party-licenses: cargo metadata does not know {sorted(missing)}")
    return packages


def allowed(expression):
    """Whether a licence expression meets the rule. `A OR B` needs one side,
    `A AND B` both. Brackets are handled; `/` is the old spelling of OR."""
    tokens = re.findall(r"\(|\)|\bOR\b|\bAND\b|[^()\s]+(?:\s+WITH\s+[^()\s]+)?", expression.replace("/", " OR "))
    position = 0

    def term():
        nonlocal position
        if position < len(tokens) and tokens[position] == "(":
            position += 1
            value = either()
            position += 1  # the closing bracket
            return value
        name = tokens[position]
        position += 1
        return name in ALLOWED

    def both():
        nonlocal position
        value = term()
        while position < len(tokens) and tokens[position] == "AND":
            position += 1
            value = term() and value
        return value

    def either():
        nonlocal position
        value = both()
        while position < len(tokens) and tokens[position] == "OR":
            position += 1
            value = both() or value
        return value

    try:
        return either() and position == len(tokens)
    except IndexError:
        return False


def outside_the_rule(found):
    problems = []
    for p in found:
        licence = p.get("license") or ""
        if p["name"] in EXCEPTIONS:
            if licence != EXCEPTIONS[p["name"]]:
                problems.append(f"{p['name']} {p['version']}: its licence is now {licence!r}, the exception was given for {EXCEPTIONS[p['name']]!r}")
        elif not licence:
            problems.append(f"{p['name']} {p['version']}: names no licence")
        elif not allowed(licence):
            problems.append(f"{p['name']} {p['version']}: {licence}")
    return problems


def licence_texts(p):
    folder = os.path.dirname(p["manifest_path"])
    texts = []
    for name in sorted(os.listdir(folder)):
        path = os.path.join(folder, name)
        if LICENCE_FILE.match(name) and os.path.isfile(path):
            with open(path, encoding="utf-8", errors="replace") as f:
                texts.append((name, f.read().rstrip()))
    return texts


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--package", required=True, help="the workspace package of the program")
    parser.add_argument("--target", help="the target triple; the default is every platform")
    parser.add_argument("--check", action="store_true", help="only check the rule")
    args = parser.parse_args()

    found = sorted(compiled_in(args.package, args.target), key=lambda p: (p["name"], p["version"]))
    problems = outside_the_rule(found)
    if problems:
        print(f"third-party-licenses: compiled into {args.package} but outside the licence rule (MIT, Apache-2.0 or BSD):", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        sys.exit(1)
    if args.check:
        print(f"{args.package}: {len(found)} packages compiled in, all within the licence rule")
        return

    # A licence text many packages share word for word (Apache-2.0 mostly)
    # is printed once, with the packages that carry it.
    texts, carriers, without = {}, {}, []
    for p in found:
        files = licence_texts(p)
        if not files:
            without.append(p)
        for name, text in files:
            key = "\n".join(line.rstrip() for line in text.splitlines())
            texts.setdefault(key, text)
            carriers.setdefault(key, []).append(f"{p['name']} {p['version']} ({name})")

    out = sys.stdout
    out.write(f"Third-party software in {args.package}\n")
    out.write("=" * 40 + "\n\n")
    out.write(f"This program is built with the {len(found)} packages below. Each is used under the\n")
    out.write("licence named with it. The licence texts the packages carry follow the list.\n\n")
    for p in found:
        out.write(f"{p['name']} {p['version']} - {p['license']}")
        if p.get("repository"):
            out.write(f" - {p['repository']}")
        out.write("\n")
    if without:
        out.write("\nThese packages carry no licence file of their own. Each is used under the\n")
        out.write("licence named in the list above, whose standard text is among those below:\n")
        for p in without:
            out.write(f"  {p['name']} {p['version']}\n")
    for key in sorted(texts, key=lambda k: (-len(carriers[k]), carriers[k][0])):
        out.write("\n" + "-" * 72 + "\n")
        out.write("Carried by: " + ", ".join(carriers[key]) + "\n\n")
        out.write(texts[key] + "\n")


if __name__ == "__main__":
    main()
