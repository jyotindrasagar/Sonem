#!/usr/bin/env bash
# dist/Sonem-linux-x86_64.tar.gz from target/release
set -euo pipefail
mkdir -p dist/Sonem
cp target/release/SonemApp target/release/sonem AI_GUIDE.md LICENSE packaging/linux/install.sh dist/Sonem/
cp assets/sonem-256.png dist/Sonem/sonem.png
strip dist/Sonem/SonemApp dist/Sonem/sonem
chmod +x dist/Sonem/{SonemApp,sonem,install.sh}
tar -C dist -czf dist/Sonem-linux-x86_64.tar.gz Sonem
