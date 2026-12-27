#!/usr/bin/env python3
"""Tests of install.sh. They need Python 3.9 or newer, and no network.

A server on this computer plays the releases page of GitHub, and the programs in the archives are small scripts.
HOME, the temporary folder and the install folder are new for each test, and PATH has only the tools that the test names.
Each test runs with /bin/sh and with every other shell of SHELLS that is there.
"""

import hashlib
import http.server
import io
import os
import re
import shutil
import signal
import subprocess
import tarfile
import tempfile
import threading
import time
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "install.sh")
SHELLS = ["/bin/sh", "/bin/dash", "/usr/bin/dash", "/bin/bash", "/usr/bin/bash"]
TOOLS = ["cat", "chmod", "gzip", "mkdir", "mktemp", "mv", "rm", "rmdir", "sed", "tail", "tar", "tr"]
TARGETS = {
    ("Darwin", "arm64"): "aarch64-apple-darwin",
    ("Darwin", "x86_64"): "x86_64-apple-darwin",
    ("Linux", "x86_64"): "x86_64-unknown-linux-musl",
    ("Linux", "aarch64"): "aarch64-unknown-linux-musl",
}


def shells():
    found = {}
    for path in SHELLS:
        if os.path.exists(path):
            found.setdefault(os.path.realpath(path), path)
    return list(found.values())


def program(version, target):
    return f"#!/bin/sh\necho 'docket v{version} {target}'\n".encode()


def archive(name, body):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as tar:
        for file, data in (("docket", body), ("LICENSE", b"MIT\n"), ("README.md", b"docket\n")):
            if data is not None:
                info = tarfile.TarInfo(f"{name}/{file}")
                info.size, info.mode = len(data), 0o755
                tar.addfile(info, io.BytesIO(data))
    return out.getvalue()


class GitHub(http.server.ThreadingHTTPServer):
    """The releases page: files by path, the newest version, and the paths that were asked for."""

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.files, self.latest, self.asked, self.slow = {}, None, [], None
        self.base = f"http://127.0.0.1:{self.server_port}/kLkA/docket/releases"

    def release(self, version, latest=True):
        sums = ""
        for target in TARGETS.values():
            name = f"docket-{version}-{target}"
            data = archive(name, program(version, target))
            self.files[f"v{version}/{name}.tar.gz"] = data
            sums += f"{hashlib.sha256(data).hexdigest()}  {name}.tar.gz\n"
        self.files[f"v{version}/checksums.txt"] = sums.encode()
        if latest:
            self.latest = version


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        hub, path = self.server, self.path.partition("/releases")[2]
        hub.asked.append(path)
        if path == "/latest":
            return self.redirect(f"/tag/v{hub.latest}" if hub.latest else "")
        if path == "" or path.startswith("/tag/"):
            return self.answer(b"a page")
        if path.startswith("/download/"):  # the real one sends a download to another host
            return self.redirect("/storage/" + path[len("/download/"):])
        file = path[len("/storage/"):]
        if hub.slow and file.endswith(".tar.gz"):
            hub.slow.set()
            time.sleep(3)
        if file in hub.files:
            return self.answer(hub.files[file])
        self.send_error(404)

    def redirect(self, path):
        self.send_response(302)
        self.send_header("Location", self.server.base + path)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def answer(self, data):
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        try:
            self.wfile.write(data)
        except OSError:
            pass

    def log_message(self, *args):
        pass


class Install(unittest.TestCase):
    shell = "/bin/sh"

    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="docket-test-")
        self.addCleanup(shutil.rmtree, self.root)
        self.home, self.tmp, self.bin = (os.path.join(self.root, d) for d in ("home", "tmp", "bin"))
        for folder in (self.home, self.tmp, self.bin):
            os.mkdir(folder)
        self.dir = os.path.join(self.home, ".local", "bin")
        self.program = os.path.join(self.dir, "docket")
        for tool in TOOLS:
            self.tool(tool)
        self.tool("curl")
        self.tool(next(t for t in ("sha256sum", "shasum", "openssl") if shutil.which(t)))
        self.system("Darwin", "arm64")
        self.hub = GitHub()
        threading.Thread(target=self.hub.serve_forever, kwargs={"poll_interval": 0.01}, daemon=True).start()
        self.addCleanup(self.hub.server_close)
        self.addCleanup(self.hub.shutdown)
        self.hub.release("0.0.1")

    def tool(self, name):
        found = shutil.which(name)
        if not found:
            self.skipTest(f"{name} is not installed")
        os.symlink(found, os.path.join(self.bin, name))

    def fake(self, name, body):
        path = os.path.join(self.bin, name)
        if os.path.lexists(path):
            os.remove(path)
        with open(path, "w") as f:
            f.write("#!/bin/sh\n" + body + "\n")
        os.chmod(path, 0o755)

    def without(self, *names):
        for name in names:
            path = os.path.join(self.bin, name)
            if os.path.lexists(path):
                os.remove(path)

    def system(self, system, machine, translated=None):
        self.fake("uname", f'case $1 in -s) echo {system} ;; -m) echo {machine} ;; esac')
        self.fake("sysctl", f"echo {translated}" if translated is not None else "exit 1")

    def env(self, **more):
        env = {"HOME": self.home, "TMPDIR": self.tmp, "PATH": self.bin, "LC_ALL": "C",
               "DOCKET_TEST_ONLY_RELEASES": self.hub.base, **more}
        return {k: v for k, v in env.items() if v is not None}

    def run_script(self, text=None, **env):
        if text is None:
            with open(SCRIPT, "rb") as f:
                text = f.read()
        return subprocess.run([self.shell], input=text, env=self.env(**env), cwd=self.root,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)

    def installs(self, version="0.0.1", target="aarch64-apple-darwin", path=None, **env):
        r = self.run_script(**env)
        path = path or self.program
        self.assertEqual((r.returncode, r.stderr), (0, b""), r)
        with open(path, "rb") as f:
            self.assertEqual(f.read(), program(version, target))
        self.assertEqual(os.stat(path).st_mode & 0o777, 0o755)
        self.assertEqual(os.listdir(os.path.dirname(path)), ["docket"])
        self.assertIn(f"docket {version} is installed: {path}\n", r.stdout.decode())
        self.clean()
        return r.stdout.decode()

    def refuses(self, *words, **env):
        before = self.state()
        r = self.run_script(**env)
        self.assertNotEqual(r.returncode, 0, r)
        for word in words:
            self.assertIn(word, r.stderr.decode())
        self.assertNotIn(b"is installed:", r.stdout)
        self.assertEqual(self.state(), before)
        self.clean()
        return r.stderr.decode()

    def state(self):
        found = {}
        for folder, _, files in os.walk(self.home):
            for file in files:
                with open(os.path.join(folder, file), "rb") as f:
                    found[os.path.join(folder, file)] = f.read()
        return found

    def clean(self):
        self.assertEqual(os.listdir(self.tmp), [])

    def test_each_system(self):
        for (system, machine), target in TARGETS.items():
            with self.subTest(target):
                self.system(system, machine)
                self.installs(target=target)

    def test_rosetta(self):
        self.system("Darwin", "x86_64", translated=1)
        self.installs(target="aarch64-apple-darwin")
        self.system("Darwin", "x86_64", translated=0)
        self.installs(target="x86_64-apple-darwin")

    def test_unknown_system(self):
        for system, machine in (("FreeBSD", "amd64"), ("Linux", "riscv64"), ("Linux", "armv7l")):
            with self.subTest(system + machine):
                self.system(system, machine)
                self.refuses(f"no ready program for {system} on {machine}",
                             "cargo install --git https://github.com/kLkA/docket docket")
        self.assertEqual(self.hub.asked, [])

    def test_wrong_checksum(self):
        self.installs()
        self.hub.release("0.0.2")
        self.hub.files["v0.0.2/docket-0.0.2-aarch64-apple-darwin.tar.gz"] += b"x"
        self.refuses("the checksum of docket-0.0.2-aarch64-apple-darwin.tar.gz is wrong")

    def test_checksums_do_not_name_the_file(self):
        self.hub.files["v0.0.1/checksums.txt"] = b"0000  docket-0.0.1-other.tar.gz\n"
        self.refuses("does not name docket-0.0.1-aarch64-apple-darwin.tar.gz")

    def test_checksums_with_a_star(self):
        self.hub.files["v0.0.1/checksums.txt"] = self.hub.files["v0.0.1/checksums.txt"].replace(b"  ", b" *")
        self.installs()

    def test_each_checksum_tool(self):
        for tool in ("sha256sum", "shasum", "openssl"):
            with self.subTest(tool):
                self.without("sha256sum", "shasum", "openssl")
                if not shutil.which(tool):
                    continue
                self.tool(tool)
                self.installs()

    def test_no_checksum_tool(self):
        self.without("sha256sum", "shasum", "openssl")
        self.refuses("needs sha256sum, shasum or openssl")
        self.assertEqual(self.hub.asked, [])

    def test_broken_checksum_tool(self):
        self.without("sha256sum", "shasum", "openssl")
        self.fake("sha256sum", "exit 1")
        self.refuses("docket was not installed")

    def test_missing_archive(self):
        del self.hub.files["v0.0.1/docket-0.0.1-aarch64-apple-darwin.tar.gz"]
        self.refuses("cannot download", "docket-0.0.1-aarch64-apple-darwin.tar.gz")

    def test_missing_checksums(self):
        del self.hub.files["v0.0.1/checksums.txt"]
        self.refuses("cannot download", "checksums.txt")

    def test_archive_without_the_program(self):
        name = "docket-0.0.1-aarch64-apple-darwin"
        for body in (None, b""):
            data = archive(name, body)
            self.hub.files[f"v0.0.1/{name}.tar.gz"] = data
            self.hub.files["v0.0.1/checksums.txt"] = f"{hashlib.sha256(data).hexdigest()}  {name}.tar.gz\n".encode()
            self.refuses(f"{name}.tar.gz")
            self.assertEqual(os.listdir(self.dir), [])

    def test_no_release(self):
        self.hub.latest = None
        self.refuses("there is no release at")

    def test_cut_script(self):
        with open(SCRIPT, "rb") as f:
            text = f.read()
        end = text.rindex(b"main")
        cuts = sorted({m.end() for m in re.finditer(rb"\n", text[:end])} | set(range(0, end, 97)) | set(range(end, end + 4)))
        for cut in cuts:
            r = self.run_script(text[:cut])
            self.assertEqual((r.stdout, self.hub.asked, self.state()), (b"", [], {}), f"cut after byte {cut}")
            self.clean()

    def test_path(self):
        line = f'export PATH="{self.dir}:$PATH"'
        self.assertIn(line, self.installs())
        for entry in (self.dir, self.dir + "/"):
            self.assertNotIn("PATH", self.installs(PATH=f"{self.bin}:{entry}"))
        self.assertEqual(list(self.state()), [self.program])  # no file of a shell

    def test_update(self):
        self.installs()
        self.hub.release("0.0.2")
        with open(self.program, "rb") as old:  # a program that runs keeps its file
            self.installs("0.0.2")
            self.assertEqual(old.read(), program("0.0.1", "aarch64-apple-darwin"))
        self.installs("0.0.2")

    def test_chosen_version(self):
        self.hub.release("0.0.2")
        for version in ("0.0.1", "v0.0.1"):
            self.installs("0.0.1", DOCKET_VERSION=version)
        self.assertNotIn("/latest", self.hub.asked)
        self.refuses("Is 0.0.9 a released version?", DOCKET_VERSION="0.0.9")

    def test_not_a_version(self):
        for version in ("new", "../../evil/1.2.3", "1.2.3/../x", "1.2.3 4", "1.2"):
            with self.subTest(version):
                self.refuses("is not a version", DOCKET_VERSION=version)
        self.assertEqual(self.hub.asked, [])

    def test_chosen_folder(self):
        folder = os.path.join(self.root, "my programs")
        out = self.installs(path=os.path.join(folder, "docket"), DOCKET_INSTALL_DIR=folder + "/", HOME=None)
        self.assertIn(f'rm "{folder}/docket"', out)
        self.installs(path=os.path.join(os.path.realpath(self.root), "relative", "docket"), DOCKET_INSTALL_DIR="relative",
                      PWD=os.path.realpath(self.root))
        self.assertEqual(self.state(), {})

    def test_no_home(self):
        self.refuses("HOME is not set", HOME=None)

    def test_folder_that_cannot_be_written(self):
        if os.geteuid() == 0:
            self.skipTest("root can write everywhere")
        os.makedirs(self.dir)
        os.chmod(self.dir, 0o555)
        self.refuses("cannot write to " + self.dir)

    def test_program_is_a_folder(self):
        os.makedirs(self.program)
        self.refuses("docket is a folder")

    def test_wget_only(self):
        self.without("curl")
        self.tool("wget")
        self.installs()
        self.hub.release("0.0.2")
        self.installs("0.0.2")
        self.refuses("404", "cannot download", DOCKET_VERSION="0.0.9")

    def test_no_download_tool(self):
        self.without("curl")
        self.refuses("needs curl or wget")

    def test_curl_stays_on_https(self):
        log = os.path.join(self.root, "log")
        self.fake("curl", f'echo "$@" >>"{log}"; exit 22')
        self.refuses(DOCKET_TEST_ONLY_RELEASES=None)
        self.refuses(DOCKET_TEST_ONLY_RELEASES=None, DOCKET_VERSION="0.0.1")
        with open(log) as f:
            calls = f.read().splitlines()
        self.assertEqual([c.split()[-1] for c in calls], [
            "https://github.com/kLkA/docket/releases/latest",
            "https://github.com/kLkA/docket/releases/download/v0.0.1/checksums.txt"])
        for call in calls:
            self.assertIn("--proto =https ", call)

    def test_wget_stays_on_https(self):
        self.without("curl")
        self.fake("wget", 'echo "  Location: http://example.org/releases/tag/v0.0.1" >&2')
        self.refuses("refused a redirect to http://example.org", DOCKET_TEST_ONLY_RELEASES=None)

    def test_the_test_address_is_only_this_computer(self):
        for address in ("https://example.org", "http://example.org", "http://127.0.0.1.example.org",
                        "http://127.0.0.1:1@example.org"):
            self.refuses("DOCKET_TEST_ONLY_RELEASES", DOCKET_TEST_ONLY_RELEASES=address)

    def test_a_signal_leaves_nothing(self):
        self.hub.slow = threading.Event()
        with open(SCRIPT, "rb") as f:
            p = subprocess.Popen([self.shell], stdin=f, env=self.env(), cwd=self.root, start_new_session=True,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.assertTrue(self.hub.slow.wait(20))
        os.killpg(p.pid, signal.SIGTERM)
        p.communicate(timeout=20)
        self.assertNotEqual(p.returncode, 0)
        self.assertEqual(self.state(), {})
        self.clean()


def load_tests(loader, tests, pattern):
    suite = unittest.TestSuite()
    for shell in shells():
        name = "Install_" + shell.strip("/").replace("/", "_")
        suite.addTests(loader.loadTestsFromTestCase(type(name, (Install,), {"shell": shell})))
    return suite


if __name__ == "__main__":
    unittest.main()
