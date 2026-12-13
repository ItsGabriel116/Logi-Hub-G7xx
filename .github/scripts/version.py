#!/usr/bin/env python3
"""Versão do Logi Hub: cálculo da próxima versão e gravação nos arquivos do Cargo.

Regra de subida (contador de odômetro, cada casa de 0 a 9, a primeira sem limite):

    1.3.8  ->  1.3.9
    1.3.9  ->  1.4.0     (nunca 1.3.10)
    1.9.9  ->  2.0.0

A primeira versão publicada é a 1.0.0. A base é a maior tag `vX.Y.Z` que existe no repositório.

Uso:
    python .github/scripts/version.py next             imprime a próxima versão (lê as tags do git)
    python .github/scripts/version.py bump 1.3.9       imprime 1.4.0 (só a conta)
    python .github/scripts/version.py apply 1.4.0      grava a versão em Cargo.toml e Cargo.lock
"""

import re
import subprocess
import sys
from pathlib import Path

FIRST = (1, 0, 0)
TAG = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
ROOT = Path(__file__).resolve().parents[2]


def parse(text):
    m = re.fullmatch(r"v?(\d+)\.(\d+)\.(\d+)", text.strip())
    if not m:
        raise ValueError(f"versão inválida: {text!r} (esperado X.Y.Z)")
    return tuple(int(g) for g in m.groups())


def fmt(v):
    return "%d.%d.%d" % v


def bump(v):
    """Próxima versão: o último número vai até 9 e então volta a 0, subindo o anterior."""
    major, minor, patch = v
    if patch < 9:
        return (major, minor, patch + 1)
    if minor < 9:
        return (major, minor + 1, 0)
    return (major + 1, 0, 0)


def next_version(tags):
    """Próxima versão a publicar, dadas as tags existentes (qualquer lista de nomes)."""
    found = [parse(t) for t in tags if TAG.match(t.strip())]
    if not found:
        return FIRST
    return max(bump(max(found)), FIRST)


def git_tags():
    out = subprocess.run(["git", "tag", "--list", "v*"], check=True, capture_output=True, text=True, cwd=ROOT)
    return out.stdout.split()


def apply(version):
    """Grava `version` em [workspace.package] do Cargo.toml e nos pacotes locais do Cargo.lock."""
    parse(version)
    toml = ROOT / "Cargo.toml"
    text = toml.read_text(encoding="utf-8")
    text, n = re.subn(
        r'(\[workspace\.package\][^\[]*?\nversion\s*=\s*")[^"]*(")', lambda m: m.group(1) + version + m.group(2), text, count=1
    )
    if n != 1:
        raise SystemExit("Cargo.toml: não achei version em [workspace.package]")
    toml.write_text(text, encoding="utf-8")

    lock = ROOT / "Cargo.lock"
    if lock.exists():
        text = lock.read_text(encoding="utf-8")
        for package in ("logihub", "logihub-desktop"):
            text, n = re.subn(
                r'(\[\[package\]\]\nname = "%s"\nversion = ")[^"]*(")' % re.escape(package),
                lambda m: m.group(1) + version + m.group(2),
                text,
                count=1,
            )
            if n != 1:
                raise SystemExit(f"Cargo.lock: não achei o pacote {package}")
        lock.write_text(text, encoding="utf-8")


def main(argv):
    if len(argv) >= 2 and argv[1] == "next":
        print(fmt(next_version(git_tags())))
    elif len(argv) == 3 and argv[1] == "bump":
        print(fmt(bump(parse(argv[2]))))
    elif len(argv) == 3 and argv[1] == "apply":
        apply(argv[2].lstrip("v"))
    else:
        raise SystemExit(__doc__)


if __name__ == "__main__":
    main(sys.argv)
