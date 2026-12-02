#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright (c) 2026 Alesson Queiroz and the Caecilia contributors.
#
# Packs the Linux build: the standalone application, the CLAP and VST 3
# bundles, a menu entry, an icon and the readme, as
# target/package/Caecilia-<version>-linux-x86_64.tar.gz (and its .sha256).
# Run from the repository root after the bundles and the standalone are built
# (.github/workflows/build.yml does). Needs no network and no root.
#
#   assets/linux/package.sh [manguebyte-checkout]

set -euo pipefail

manguebyte="${1:-../manguebyte}"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
name="Caecilia-${version}-linux-x86_64"
out="target/package"
root="${out}/${name}"

rm -rf "${root}"
mkdir -p "${root}/plugins"

install -m 0755 target/caecilia-release/caecilia "${root}/caecilia"
install -m 0644 assets/linux/caecilia.desktop "${root}/caecilia.desktop"
install -m 0644 assets/brand/caecilia-icon-512.png "${root}/caecilia.png"
install -m 0644 assets/linux/README-LINUX.txt "${root}/README-LINUX.txt"
install -m 0644 LICENSE NOTICE THIRD_PARTY_NOTICES.md "${root}/"
install -m 0755 target/bundled/Caecilia.clap "${root}/plugins/Caecilia.clap"
cp -r target/bundled/Caecilia.vst3 "${root}/plugins/Caecilia.vst3"

{
    echo "Caecilia ${version}"
    echo "Caecilia commit:   $(git rev-parse HEAD)"
    echo "Manguebyte commit: $(git -C "${manguebyte}" rev-parse HEAD)"
    echo "Manguebyte ref:    ${MANGUEBYTE_REF:-unknown}"
    echo "Compiler:          $(rustc --version)"
    echo "Built:             $(date -u +%Y-%m-%dT%H:%M:%SZ) on $(. /etc/os-release && echo "${PRETTY_NAME}")"
} > "${root}/BUILD-INFO.txt"

# Everything the package needs must be in it: the libraries it links are the
# system's. Say which, and fail if one cannot be found even here.
for f in "${root}/caecilia" "${root}/plugins/Caecilia.clap"; do
    echo "== ${f}"
    ldd "${f}"
    if ldd "${f}" | grep -q "not found"; then
        echo "a library is missing" >&2
        exit 1
    fi
    echo "newest glibc symbol: $(objdump -T "${f}" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -n1)"
done

tar --sort=name --owner=0 --group=0 --numeric-owner -C "${out}" -czf "${out}/${name}.tar.gz" "${name}"
(cd "${out}" && sha256sum "${name}.tar.gz" > "${name}.tar.gz.sha256")
tar -tzf "${out}/${name}.tar.gz"
echo "${out}/${name}.tar.gz"
