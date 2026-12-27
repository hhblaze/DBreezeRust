#!/usr/bin/env bash
set -euo pipefail
mkdir -p .artifacts/linux-tools
cd .artifacts/linux-tools
for pkg in libc6 libc6-dev libgcc-s1 libgcc-s1-arm64-cross libc6-arm64-cross libc6-dev-arm64-cross qemu-user-static; do
  ver=$(apt-cache madison "$pkg" | grep " noble/" | head -1 | cut -d"|" -f2 | tr -d " ")
  apt-get download "$pkg=$ver"
done
for f in *.deb; do dpkg-deb -x "$f" root; done
