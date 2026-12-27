#!/usr/bin/env python3
"""Checks that the documents are true. It needs Python 3.9 or newer, cargo, and the program: `cargo build` makes it.

- The version is the same everywhere, and so is the version of Rust.
- Each link to a file or a heading of this repository has a target.
- docket knows each command and each flag of a block `sh` and of a sentence.
- A command after `<!-- run: ... -->` prints what the document shows. After `<!-- part -->` a line `...` stands for lines that are left out.
- A block `rust` compiles, and a block `rust,part` stands in the source of the small service of the tests.

DOCKET names another program. Names of the checks as arguments run only these.
"""

import json
import os
import pty
import re
import shlex
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DOCKET = os.path.abspath(os.environ.get("DOCKET") or os.path.join(ROOT, "target", "debug", "docket"))
FENCE = re.compile(r"^```([^\n]*)\n(.*?)^```$", re.DOTALL | re.MULTILINE)
problems = []


def read(path):
    with open(os.path.join(ROOT, path), encoding="utf-8") as f:
        return f.read()


def bad(path, text):
    problems.append(f"{path}: {text}")


def documents():
    out = subprocess.run(["git", "-C", ROOT, "ls-files", "-z", "-co", "--exclude-standard", "*.md"], check=True, stdout=subprocess.PIPE)
    return sorted(p for p in out.stdout.decode().split("\0") if p and os.path.exists(os.path.join(ROOT, p)))


def versions():
    package = read("Cargo.toml").split("[workspace.package]")[1]
    version = re.search(r'^version = "(\d+\.\d+\.\d+)"$', package, re.MULTILINE)[1]
    rust = re.search(r'^rust-version = "(.*)"$', package, re.MULTILINE)[1]
    for path in ("plugin.json", ".claude-plugin/plugin.json"):
        if json.loads(read(path))["version"] != version:
            bad(path, f"the version is not {version}")
    for path, text in {
        "skills/docket/SKILL.md": f"`docket` v{version} or later",
        ".github/ISSUE_TEMPLATE/bug.yml": f"'docket v{version}, commit ",
        "README.md": f"Rust {rust} ",
        "CONTRIBUTING.md": f"Rust {rust} ",
    }.items():
        if text not in read(path):
            bad(path, f"it does not say {text!r}")
    for name, needed in re.findall(r'^(docket-[a-z]+) = \{.*version = "(.*?)"', read("Cargo.toml"), re.MULTILINE):
        if needed != version:
            bad("Cargo.toml", f"{name} is needed as {needed} and not as {version}")
    newest = re.search(r"^## (\S+) - \d{4}-\d{2}-\d{2}$", read("CHANGELOG.md"), re.MULTILINE)
    if not newest or newest[1] != version:
        bad("CHANGELOG.md", f"the newest entry is not {version}")


def headings(path):
    text, found = FENCE.sub("", read(path)), []
    for title in re.findall(r"^#+ (.*)$", text, re.MULTILINE):
        title = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", title).lower()
        found.append(re.sub(r"[^\w\- ]", "", title).replace(" ", "-"))
    return found


def links():
    for path in documents():
        text = re.sub(r"`[^`\n]*`", "", FENCE.sub("", read(path)))
        for link in re.findall(r"\]\(([^)\s]+)\)", text):
            if re.match(r"[a-z]+:", link):
                continue
            file, _, heading = link.partition("#")
            target = os.path.normpath(os.path.join(os.path.dirname(path), file)) if file else path
            if not os.path.exists(os.path.join(ROOT, target)):
                bad(path, f"no file for the link {link}")
            elif heading and heading not in headings(target):
                bad(path, f"no heading for the link {link}")


def known():
    """The commands of the help with their flags, and the flags of every command."""
    text = subprocess.run([DOCKET, "--help"], check=True, stdout=subprocess.PIPE, env=environment(tempfile.gettempdir())).stdout.decode()
    commands, name = {}, None
    for line in text.split("commands:\n", 1)[1].split("\ndocket <command>")[0].split("\n"):
        command, flag = re.match(r"  ([a-z]\S*(?: [a-z][a-z-]*)?)", line), re.match(r"      --([a-z-]+)", line)
        if command:
            name = command[1]
            commands[name] = set()
        elif flag:
            commands[name].add(flag[1])
    return commands, set(re.findall(r"^  --([a-z-]+)", text, re.MULTILINE)) | {"help", "version"}


def shell_words(line):
    """The words of the first command of a line."""
    line = re.sub(r"<([A-Za-z]+)>", r"\1", re.sub(r'"\$\(.*\)"', "x", line))
    reader = shlex.shlex(line, posix=True, punctuation_chars="|>&;()")
    reader.whitespace_split = True
    words = []
    for word in reader:
        if set(word) <= set("|>&;()"):
            break
        words.append(word)
    return words


def commands():
    names, common = known()
    for path in documents():
        text = read(path)
        blocks = "\n".join(body for kind, body in FENCE.findall(text) if kind == "sh").replace("\\\n", " ")
        lines = re.findall(r"^(?:[a-z]+=\$\()?(docket .*)$", blocks, re.MULTILINE)
        lines += re.findall(r"`(docket [a-z-][^`\n]*)`", FENCE.sub("", text))
        for line in lines:
            words = shell_words(line)[1:]
            flags = [w[2:].split("=")[0] for w in words if w.startswith("--")]
            while words and words[0].startswith("--"):
                words.pop(0)
            name = next((n for n in (" ".join(words[:2]), " ".join(words[:1])) if n in names), None)
            group = len(words) == 1 and any(n.startswith(words[0] + " ") for n in names)
            if words and not name and not group:
                bad(path, f"docket has no such command: {line}")
            for flag in flags:
                if flag not in common and flag not in names.get(name, ()):
                    bad(path, f"docket {name} has no flag --{flag}")


def environment(home):
    """No variable of the caller, and no program for the keychain."""
    return {"HOME": home, "PATH": home, "LANG": "C.UTF-8"}


def run(args, home):
    """Runs docket in a terminal of its own, where somebody types yes. Gives the output and the exit status."""
    child, terminal = pty.fork()
    if child == 0:
        try:
            os.chdir(home)
            os.execve(DOCKET, ["docket", *args], environment(home))
        finally:
            os._exit(127)
    out, answered = b"", False
    while True:
        try:
            part = os.read(terminal, 65536)
        except OSError:
            break
        if not part:
            break
        out += part
        if not answered and out.endswith(b"Type yes: "):
            os.write(terminal, b"yes\n")
            answered = True
    os.close(terminal)
    status = os.waitstatus_to_exitcode(os.waitpid(child, 0)[1])
    return out.decode().replace("\r\n", "\n"), status


def plain(text):
    """Takes away what is different in each run: hashes and times of plans."""
    text = re.sub(r"\b[0-9a-f]{64}\b", "<hash>", text)
    text = re.sub(r"\b(?=[a-f]*[0-9])[0-9a-f]{12}\b(?=  |\s\()", "<hash>", text)
    text = re.sub(r"made \d+s ago", "made 0s ago", text)
    return re.sub(r"(valid until: |\"(?:created|expires)\": \")20\d\d-\d\d-\d\dT[0-9:.]+Z", r"\1<time>", text)


def excerpt(shown, printed):
    at, skip = 0, False
    for line in shown:
        if line == "...":
            skip = True
            continue
        while skip and at < len(printed) and printed[at] != line:
            at += 1
        if at == len(printed) or printed[at] != line:
            return False
        at, skip = at + 1, False
    return skip or at == len(printed)


def examples():
    form = re.compile(r"<!-- (?:run: (?P<run>[^\n]*?)|part) -->\n```console\n\$ docket (?P<args>[^\n]*)\n(?P<out>.*?)^```$", re.DOTALL | re.MULTILINE)
    if os.path.exists("/etc/docket/settings.json") or os.path.exists(os.path.expanduser("~/.config/docket/settings.json")):
        sys.exit("this computer has a settings.json of docket, and its program would answer in place of the test")
    for path in documents():
        text = read(path)
        found = list(form.finditer(text))
        if len(found) != len(re.findall(r"^<!-- (?:run:.*|part) -->$", text, re.MULTILINE)):
            bad(path, "an example has another form")
        home, plan = tempfile.mkdtemp(prefix="docket-documents-"), ""
        with open(os.path.join(home, "report.csv"), "w", encoding="utf-8") as f:
            f.write("name,size\nroses,3\n")
        for m in found:
            args = shlex.split(re.sub(r"\b[0-9a-f]{64}\b", lambda _: plan, m["args"]))
            if m["run"] and plain(m["run"].replace("$PLAN", "0" * 64)) != plain("docket " + m["args"]):
                bad(path, f"the comment and the command are different: {m['args']}")
            out, status = run(args, home)
            plan = (re.findall(r'"?hash"?: +"?([0-9a-f]{64})', out) or [plan])[-1]
            shown, _, code = m["out"].partition("$ echo $?\n")
            shown, printed = plain(shown).split("\n"), plain(out).split("\n")
            if (code or "0\n") != f"{status}\n":
                bad(path, f"{m['args']} ends with {status}")
            if not (shown == printed if m["run"] else excerpt(shown, printed)):
                bad(path, f"docket {m['args']} prints\n{out}")
        shutil.rmtree(home)


def code():
    parts = read("crates/docket-core/src/testing/memory.rs")
    programs = []
    for path in documents():
        for kind, body in FENCE.findall(read(path)):
            if kind == "rust":
                programs.append((path, body))
            elif kind == "rust,part" and body not in parts:
                bad(path, f"this is not in memory.rs:\n{body}")
    folder = os.path.join(ROOT, "target", "documents")
    os.makedirs(os.path.join(folder, "src", "bin"), exist_ok=True)
    needs = "".join(f'docket-{n} = {{ path = "../../crates/docket-{n}" }}\n' for n in ("base", "core", "jira"))
    with open(os.path.join(folder, "Cargo.toml"), "w", encoding="utf-8") as f:
        f.write(f'[workspace]\n[package]\nname = "documents"\nversion = "0.0.0"\nedition = "2021"\n[dependencies]\n{needs}')
    shutil.copy(os.path.join(ROOT, "Cargo.lock"), folder)
    for old in os.listdir(os.path.join(folder, "src", "bin")):
        os.remove(os.path.join(folder, "src", "bin", old))
    for n, (path, body) in enumerate(programs):
        with open(os.path.join(folder, "src", "bin", f"example{n}.rs"), "w", encoding="utf-8") as f:
            f.write(f"// {path}\n#![allow(dead_code)]\n{body}" + ("" if "fn main()" in body else "\nfn main() {}\n"))
    done = subprocess.run(["cargo", "check", "--quiet", "--manifest-path", os.path.join(folder, "Cargo.toml"), "--target-dir", os.path.join(ROOT, "target")], check=False)
    if done.returncode:
        bad("documents", "a block with Rust does not compile")


def files():
    guide = read("docs/guide.md")
    for name in ("rules.yaml", "fields.yaml"):
        text = read(f"examples/{name}")
        if f"```yaml\n{text}```" not in guide:
            bad("docs/guide.md", f"it does not show examples/{name}")
        if text != read(f"crates/docket-jira/src/fake/{name}"):
            bad(f"examples/{name}", "the demo of Jira has another file")
    if f"```yaml\n{read('examples/team-rule/rules.yaml')}```" not in read("examples/team-rule/README.md"):
        bad("examples/team-rule/README.md", "it does not show rules.yaml")


CHECKS = [versions, links, files, commands, examples, code]
chosen = sys.argv[1:]
unknown = set(chosen) - {c.__name__ for c in CHECKS}
if unknown:
    sys.exit(f"no such check: {', '.join(sorted(unknown))}")
for check in CHECKS:
    if not chosen or check.__name__ in chosen:
        check()
for p in problems:
    print(p, file=sys.stderr)
sys.exit(1 if problems else 0)
