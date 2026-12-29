#!/usr/bin/env python3
"""Свои устройства и платформа (ADR 0048). Образ и Alpine не нужны.

Диспетчер проверяется всегда. Туннель и брандмауэр: два устройства в своих
сетевых пространствах, нужны root, ip, wg, nft, cargo, IPv6 и WireGuard в ядре
или программа wireguard-go. Ключ в TPM: нужны
ssh-tpm-keygen и ssh-tpm-agent, собранные с CGO (в них тогда есть модель TPM), и ssh-add. Чего нет, то пропускается.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FILES = ROOT / "build/files/device"


def tree(top: Path, name: str) -> Path:
    """Копия того, что ставится в образ, с корнем в своём каталоге."""
    root = top / name
    (root / "usr/sbin").mkdir(parents=True)
    (root / "usr/bin").mkdir()
    for tool in ("agos-platform", "agos-device"):
        shutil.copy(FILES / tool, root / "usr/sbin" / tool)
    shutil.copy(FILES / "agos-key", root / "usr/bin/agos-key")
    shutil.copytree(FILES / "platform", root / "usr/libexec/agos/platform")
    return root


def run(*args: object, **kw: object) -> subprocess.CompletedProcess[str]:
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, timeout=60, **kw)


class Platform(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tree(Path(tmp.name), "r")
        self.tool = self.root / "usr/sbin/agos-platform"

    def test_fixed_list(self) -> None:
        self.assertEqual(run(self.tool).returncode, 2)
        for wrong in ("rm", "../pc/slot", "slot boot-good", "factory-reset"):
            self.assertEqual(run(self.tool, wrong).returncode, 2, wrong)
        extra = self.root / "usr/libexec/agos/platform/pc/evil"
        extra.write_text("#!/bin/sh\necho evil\n")
        extra.chmod(0o755)
        self.assertEqual(run(self.tool, "evil").returncode, 2)

    @unittest.skipUnless(os.uname().machine == "x86_64", "проверка для ПК")
    def test_environment_does_not_choose(self) -> None:
        (self.root / "proc").mkdir()
        (self.root / "proc/cmdline").write_text("agos.slot=b quiet\n")
        fake = self.root / "fake"
        fake.mkdir()
        (fake / "uname").write_text("#!/bin/sh\necho aarch64\n")
        (fake / "uname").chmod(0o755)
        done = run(self.tool, "slot", env={"PATH": f"{fake}:/usr/bin:/bin"})
        self.assertEqual((done.returncode, done.stdout), (0, "b\n"))
        self.assertEqual(run(self.tool, "tpm-device").returncode, 3)

    def test_phone_is_only_a_shape(self) -> None:
        self.tool.write_text(self.tool.read_text().replace('case "$(uname -m)" in', "case aarch64 in"))
        self.assertEqual(run(self.tool, "name").stdout, "phone\n")
        done = run(self.tool, "boot-good")
        self.assertEqual(done.returncode, 3)
        self.assertIn("ещё не сделана", done.stderr)

    @unittest.skipUnless(os.uname().machine == "x86_64", "проверка для ПК")
    def test_boot_good_gives_the_try_back_to_own_slot(self) -> None:
        r = self.root
        (r / "proc").mkdir()
        (r / "proc/cmdline").write_text("agos.slot=a\n")
        (r / "usr/share/agos").mkdir(parents=True)
        (r / "usr/share/agos/boot.sh").write_text(
            'disk_of() { echo "disk-of-$1"; }\nset_tries() { echo "$@"; }\n'
        )
        (r / "sys/dev/block").mkdir(parents=True)
        (r / "sys/devices/vda2").mkdir(parents=True)
        (r / "sys/dev/block/254:2").symlink_to(r / "sys/devices/vda2")
        (r / "run").mkdir()
        (r / "run/agos-system").write_text("254:2\n")
        done = run(self.tool, "boot-good")
        self.assertEqual((done.returncode, done.stdout), (0, "disk-of-vda2 a +1\n"), done.stderr)


def kernel_wireguard() -> bool:
    if os.geteuid() != 0 or not shutil.which("ip"):
        return False
    name = f"wgt{os.getpid() % 100000}"
    if run("ip", "link", "add", "dev", name, "type", "wireguard").returncode != 0:
        return False
    run("ip", "link", "del", name)
    return True


KERNEL_WG = kernel_wireguard()
CAN_NET = os.geteuid() == 0 and Path("/proc/net/if_inet6").exists() and all(shutil.which(t) for t in ("ip", "wg", "nft", "cargo")) and (
    KERNEL_WG or shutil.which("wireguard-go") is not None
)

FAKE_MODEL = """
import socketserver, sys
class H(socketserver.StreamRequestHandler):
    def handle(self):
        line = self.rfile.readline().decode()
        length = 0
        while (h := self.rfile.readline().decode().strip()):
            if h.lower().startswith("content-length:"):
                length = int(h.split(":")[1])
        body = self.rfile.read(length).decode()
        answer = "answered " + line.split()[1] + " " + body
        self.wfile.write(f"HTTP/1.1 200 OK\\r\\nContent-Length: {len(answer.encode())}\\r\\n\\r\\n{answer}".encode())
socketserver.ThreadingUnixStreamServer(sys.argv[1], H).serve_forever()
"""

ASK = """
import socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(10); s.connect(sys.argv[1])
method, path, body = sys.argv[2], sys.argv[3], sys.argv[4]
s.sendall(f"{method} {path} HTTP/1.1\\r\\nContent-Length: {len(body)}\\r\\n\\r\\n{body}".encode())
got = b""
while (part := s.recv(4096)):
    got += part
print(got.decode())
"""

DIAL = """
import socket, sys
try:
    socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=2).close()
    print("open")
except OSError:
    print("closed")
"""

LISTEN = """
import socket, sys, time
s = socket.socket(socket.AF_INET6 if ":" in sys.argv[1] else socket.AF_INET)
s.bind((sys.argv[1], int(sys.argv[2]))); s.listen(); time.sleep(120)
"""


@unittest.skipUnless(CAN_NET, "нужны root, ip, wg, nft, cargo, IPv6 и WireGuard (в ядре или wireguard-go)")
class Devices(unittest.TestCase):
    """Два устройства: desk отдаёт модель, lap спрашивает."""

    @classmethod
    def setUpClass(cls) -> None:
        subprocess.run(["cargo", "build", "--release", "--locked"], cwd=ROOT / "peer", check=True, capture_output=True)
        cls.link = ROOT / "peer/target/release/agos-link"

    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.top = Path(tmp.name)
        self.ns = {name: f"agos-{name}-{os.getpid()}" for name in ("desk", "lap")}
        for name, ns in self.ns.items():
            self.check("ip", "netns", "add", ns)
            self.addCleanup(run, "ip", "netns", "del", ns)
            tree(self.top, name)
        self.check("ip", "link", "add", "v0", "netns", self.ns["desk"], "type", "veth", "peer", "name", "v0", "netns", self.ns["lap"])
        for name, ip in (("desk", "10.9.0.1"), ("lap", "10.9.0.2")):
            self.inside(name, "ip", "addr", "add", f"{ip}/24", "dev", "v0")
            self.inside(name, "ip", "link", "set", "v0", "up")
            self.inside(name, "ip", "link", "set", "lo", "up")
            self.inside(name, "ip", "route", "add", "default", "dev", "v0")
            self.inside(name, "nft", "-f", FILES / "firewall.nft")
            self.device(name, "name", name)
            if not KERNEL_WG:
                self.userspace_tunnel(name)

    def userspace_tunnel(self, name: str) -> None:
        """В ядре нет WireGuard: тот же протокол держит wireguard-go. Сокеты управления
        общие на все пространства, поэтому имена интерфейсов у устройств разные."""
        iface = f"wg{os.getpid() % 10000}{name}"
        tool = self.top / name / "usr/sbin/agos-device"
        tool.write_text(tool.read_text().replace("IFACE=agos0", f"IFACE={iface}"))
        self.start(name, "wireguard-go", "-f", iface)
        self.wait_for(Path(f"/var/run/wireguard/{iface}.sock"))

    def check(self, *args: object) -> str:
        done = run(*args)
        self.assertEqual(done.returncode, 0, f"{args}: {done.stderr}")
        return done.stdout

    def inside(self, name: str, *args: object) -> str:
        return self.check("ip", "netns", "exec", self.ns[name], *args)

    def device(self, name: str, *args: str) -> str:
        return self.inside(name, self.top / name / "usr/sbin/agos-device", *args)

    def refused(self, name: str, *args: str) -> str:
        done = run("ip", "netns", "exec", self.ns[name], self.top / name / "usr/sbin/agos-device", *args)
        self.assertNotEqual(done.returncode, 0, args)
        return done.stderr

    def start(self, name: str, *args: object) -> None:
        child = subprocess.Popen(["ip", "netns", "exec", self.ns[name], *map(str, args)])
        self.addCleanup(child.wait)
        self.addCleanup(child.kill)

    def dial(self, name: str, ip: str, port: int) -> str:
        return self.inside(name, sys.executable, "-c", DIAL, ip, str(port)).strip()

    def wait_for(self, path: Path, there: bool = True) -> None:
        for _ in range(200):
            if path.exists() == there:
                return
            time.sleep(0.1)
        self.fail(f"{path}: {'не появился' if there else 'не исчез'}")

    def pair(self) -> None:
        cards = {name: self.device(name, "card").strip() for name in self.ns}
        self.assertIn(" 10.9.0.1:51820", cards["desk"])
        self.device("desk", "add", cards["lap"])
        self.device("lap", "add", cards["desk"])

    def test_bad_cards(self) -> None:
        good = self.device("lap", "card").split()
        for card in (
            "hello",
            f"agos1 a/b {good[2]} -",
            "agos1 x short= -",
            f"agos1 x {good[2]} host:99999",
            f"agos1 x {good[2]} $(id):1",
            f"agos1 x {good[2]} - ssh-ed25519 AA;rm",
            f"agos1 x {good[2]} - ssh-ed25519",
        ):
            self.refused("desk", "add", card)
        self.assertIn("этого же устройства", self.refused("lap", "add", " ".join(good)))
        self.refused("desk", "use", "nobody")
        self.refused("desk", "remove", "../name")

    def test_model_goes_through_the_tunnel_and_nothing_else_is_open(self) -> None:
        self.start("desk", sys.executable, "-c", LISTEN, "0.0.0.0", 22)
        model = self.top / "model.sock"
        self.start("desk", sys.executable, "-c", FAKE_MODEL, model)
        self.wait_for(model)
        self.pair()
        address = self.device("desk", "own-address").strip()
        self.start("desk", self.link, "serve", f"[{address}]:7747", model)
        time.sleep(0.5)
        # Пока человек не открыл модель, не проходит ничего, даже туннель.
        self.assertEqual(self.dial("lap", address, 7747), "closed")
        self.device("desk", "share", "on")
        self.device("lap", "use", "desk")
        self.assertEqual(self.device("lap", "used-address").strip(), address)
        self.assertIn("отвечает её модель", self.device("lap", "list"))
        sock = self.top / "borrowed.sock"
        self.start("lap", self.link, "borrow", f"[{address}]:7747", sock)
        self.wait_for(sock)
        answer = self.inside("lap", sys.executable, "-c", ASK, sock, "POST", "/v1/chat/completions", '{"q":1}')
        self.assertIn('answered /v1/chat/completions {"q":1}', answer)
        self.assertIn("403", self.inside("lap", sys.executable, "-c", ASK, sock, "GET", "/slots", ""))
        # Мимо туннеля не открыто ничего: ни SSH, ни порт модели.
        self.assertEqual(self.dial("lap", "10.9.0.1", 22), "closed")
        self.assertEqual(self.dial("lap", "10.9.0.1", 7747), "closed")
        # И по туннелю только модель.
        self.start("desk", sys.executable, "-c", LISTEN, address, 8000)
        time.sleep(0.5)
        self.assertEqual(self.dial("lap", address, 8000), "closed")
        # Забытое устройство больше не подключается.
        self.device("desk", "remove", "lap")
        self.wait_for(sock, there=False)
        self.assertNotIn("51820", self.inside("desk", "nft", "list", "chain", "inet", "agos", "peers"))


KEY_TOOLS = ("ssh-tpm-keygen", "ssh-tpm-agent", "ssh-add", "setpriv")


@unittest.skipUnless(os.geteuid() == 0 and all(shutil.which(t) for t in KEY_TOOLS), "нужны root, ssh-tpm-agent и ssh-add")
class Key(unittest.TestCase):
    """Вместо настоящего TPM модель внутри программы: SSH_TPM_AGENT_SWTPM это ключ самого ssh-tpm-agent."""

    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        top = Path(tmp.name)
        top.chmod(0o755)
        self.root = tree(top, "r")
        self.home = top / "home"
        self.home.mkdir()
        os.chown(self.home, 65534, 65534)
        shutil.rmtree("/var/tmp/ssh-tpm-agent", ignore_errors=True)
        self.addCleanup(shutil.rmtree, "/var/tmp/ssh-tpm-agent", True)
        self.env = {"PATH": os.environ["PATH"], "HOME": str(self.home), "SSH_TPM_AGENT_SWTPM": "1"}

    def nobody(self, *args: object) -> subprocess.CompletedProcess[str]:
        return run("setpriv", "--reuid=65534", "--regid=65534", "--clear-groups", *args, env=self.env)

    def test_no_tpm_no_key(self) -> None:
        done = self.nobody(self.root / "usr/bin/agos-key")
        self.assertEqual(done.returncode, 3, done.stderr)
        self.assertFalse((self.home / ".ssh").exists())

    def test_key_is_made_once_and_the_agent_offers_it(self) -> None:
        (self.root / "dev").mkdir()
        (self.root / "dev/tpmrm0").touch()
        first = self.nobody(self.root / "usr/bin/agos-key")
        self.assertEqual(first.returncode, 0, first.stderr)
        self.assertTrue(first.stdout.startswith("ecdsa-sha2-nistp256 "), first.stdout)
        self.assertEqual(self.nobody(self.root / "usr/bin/agos-key").stdout, first.stdout)
        self.assertFalse((self.home / ".ssh/id_agos").exists())
        sock = self.home / "agent.sock"
        agent = subprocess.Popen(
            ["setpriv", "--reuid=65534", "--regid=65534", "--clear-groups", "ssh-tpm-agent", "-l", str(sock)],
            env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        self.addCleanup(agent.wait)
        self.addCleanup(agent.kill)
        for _ in range(100):
            if sock.exists():
                break
            time.sleep(0.1)
        self.env["SSH_AUTH_SOCK"] = str(sock)
        listed = self.nobody("ssh-add", "-L")
        self.assertIn(first.stdout.split()[1], listed.stdout, listed.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
