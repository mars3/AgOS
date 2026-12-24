#!/usr/bin/env python3
"""Пакеты образа строго по packages.lock.

fetch  — собрать в хранилище ровно те файлы apk, что названы в блокировке.
check  — сравнить поставленное в корень с блокировкой.
lock   — записать новую блокировку по корню, где стоят свежие пакеты.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import sys
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ARCH = "x86_64"
HEADER = [
    "# AgOS package lock",
    "# base: Alpine Linux v3.25 x86_64, minirootfs 3.25.1",
    "# minirootfs-sha256: b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53",
]


class PackageError(Exception):
    pass


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()


def read_lock(path: Path) -> list[tuple[str, str, str]]:
    rows = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        fields = line.split()
        if len(fields) != 3:
            raise PackageError(f"{path.name}: непонятная строка «{line}»")
        rows.append((fields[0], fields[1], fields[2]))
    if not rows:
        raise PackageError(f"{path.name}: нет ни одного пакета")
    return rows


def read_repositories(path: Path) -> list[str]:
    lines = (line.strip() for line in path.read_text(encoding="utf-8").splitlines())
    return [line.rstrip("/") for line in lines if line and not line.startswith("#")]


def installed(rootfs: Path) -> list[tuple[str, str]]:
    db = next((p for p in (rootfs / "lib/apk/db/installed", rootfs / "usr/lib/apk/db/installed") if p.is_file()), None)
    if db is None:
        raise PackageError(f"в {rootfs} нет базы apk")
    pkgs, cur = [], {}
    for line in [*db.read_text(encoding="utf-8", errors="replace").splitlines(), ""]:
        if not line.strip():
            if "P" in cur and "V" in cur:
                pkgs.append((cur["P"], cur["V"]))
            cur = {}
        elif len(line) > 2 and line[1] == ":":
            cur[line[0]] = line[2:]
    return sorted(pkgs)


def download(filename: str, repos: list[str], target: Path) -> bool:
    """False, если файла нет ни в одном репозитории. Обрыв сети — ошибка."""
    partial = target.with_name(target.name + ".partial")
    for repo in repos:
        try:
            with urllib.request.urlopen(f"{repo}/{ARCH}/{filename}", timeout=180) as r, partial.open("wb") as out:
                while chunk := r.read(1 << 20):
                    out.write(chunk)
                size = r.headers.get("Content-Length")
            if size is not None and partial.stat().st_size != int(size):
                raise PackageError(f"{filename}: загрузка оборвалась")
        except urllib.error.HTTPError as e:
            if e.code == 404:
                continue
            raise PackageError(f"{filename}: {repo} ответил {e.code}") from e
        except OSError as e:
            raise PackageError(f"{filename}: {repo} недоступен ({e})") from e
        os.replace(partial, target)
        return True
    return False


def from_cache(name: str, ver: str, cache: Path) -> list[Path]:
    # apk кладёт в кэш имя-версия.хеш.apk
    return [cache / f"{name}-{ver}.apk", *cache.glob(f"{name}-{ver}.*.apk")]


def fetch(lock: Path, repositories: Path, store: Path, cache: Path) -> int:
    repos = read_repositories(repositories)
    store.mkdir(parents=True, exist_ok=True)

    def one(row: tuple[str, str, str]) -> str | None:
        name, ver, digest = row
        target = store / f"{name}-{ver}.apk"
        if target.is_file() and sha256(target) == digest:
            return None
        for hit in from_cache(name, ver, cache):
            if hit.is_file() and sha256(hit) == digest:
                partial = target.with_name(target.name + ".partial")
                partial.write_bytes(hit.read_bytes())
                os.replace(partial, target)
                return None
        try:
            if not download(target.name, repos, target):
                return f"{name} {ver}: этой версии в Alpine больше нет"
        except PackageError as e:
            return str(e)
        if sha256(target) != digest:
            target.unlink()
            return f"{name} {ver}: sha256 не совпал с блокировкой, файл удалён"
        return None

    rows = read_lock(lock)
    with ThreadPoolExecutor(8) as pool:
        errors = [e for e in pool.map(one, rows) if e]
    if errors:
        raise PackageError(
            "не собраны пакеты из packages.lock:\n  " + "\n  ".join(errors)
            + "\nЕсли версии больше нет в Alpine: возьмите файл из .packages на машине, где образ уже"
            "\nсобирался, или перейдите на свежие версии командой make lock и посмотрите git diff packages.lock."
        )
    return len(rows)


def covers(lock: Path, world: Path) -> None:
    missing = set(world.read_text(encoding="utf-8").split()) - {r[0] for r in read_lock(lock)}
    if missing:
        raise PackageError(f"в packages.lock нет пакетов из build/world: {', '.join(sorted(missing))}. Нужен make lock")


def check(lock: Path, rootfs: Path) -> int:
    want = {(name, ver) for name, ver, _ in read_lock(lock)}
    got = set(installed(rootfs))
    if want != got:
        lines = [f"  лишний: {n} {v}" for n, v in sorted(got - want)]
        lines += [f"  не встал: {n} {v}" for n, v in sorted(want - got)]
        raise PackageError("корень не совпал с packages.lock:\n" + "\n".join(lines))
    return len(got)


def write_lock(lock: Path, rootfs: Path, repositories: Path, store: Path, cache: Path) -> int:
    repos = read_repositories(repositories)
    store.mkdir(parents=True, exist_ok=True)
    rows = []
    for name, ver in installed(rootfs):
        target = store / f"{name}-{ver}.apk"
        hits = [p for p in from_cache(name, ver, cache) if p.is_file()]
        if len(hits) == 1:
            target.write_bytes(hits[0].read_bytes())
        elif not download(target.name, repos, target):
            raise PackageError(f"{name} {ver}: стоит в корне, но в репозитории файла нет")
        rows.append(f"{name} {ver} {sha256(target)}")
    if not rows:
        raise PackageError("в корне нет пакетов")
    header = [*HEADER, "# repositories:", *(f"#   {r}" for r in repos), "# columns: name version sha256"]
    tmp = lock.with_name(lock.name + ".new")
    tmp.write_text("\n".join([*header, *rows, ""]), encoding="utf-8")
    os.replace(tmp, lock)
    return len(rows)


def main() -> None:
    root = Path(__file__).resolve().parents[1]
    p = argparse.ArgumentParser()
    p.add_argument("command", choices=["fetch", "covers", "check", "lock"])
    p.add_argument("--rootfs", type=Path)
    p.add_argument("--lock", type=Path, default=root / "packages.lock")
    p.add_argument("--repositories", type=Path, default=root / "build/repositories")
    p.add_argument("--store", type=Path, default=root / ".packages")
    p.add_argument("--cache", type=Path, default=root / ".build/apk-cache")
    a = p.parse_args()
    if a.command in ("check", "lock") and a.rootfs is None:
        p.error("нужен --rootfs")
    try:
        if a.command == "covers":
            covers(a.lock, root / "build/world")
        elif a.command == "fetch":
            covers(a.lock, root / "build/world")
            print(f"lock: на месте {fetch(a.lock, a.repositories, a.store, a.cache)} пакетов")
        elif a.command == "check":
            print(f"lock: корень совпал, пакетов {check(a.lock, a.rootfs)}")
        else:
            print(f"lock: записан, пакетов {write_lock(a.lock, a.rootfs, a.repositories, a.store, a.cache)}")
    except PackageError as e:
        sys.exit(f"agos: {e}")


if __name__ == "__main__":
    main()
