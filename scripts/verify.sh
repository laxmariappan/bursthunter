#!/usr/bin/env bash
# Runs every check that exists so far. Missing parts are skipped, not failed.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"; cd "$ROOT"
. "$ROOT/scripts/node-env.sh"
step() { printf "\n\033[1m== %s\033[0m\n" "$1"; }

if [ -f engine/Cargo.toml ]; then
  step "engine: fmt";    (cd engine && cargo fmt --check)
  step "engine: clippy"; (cd engine && cargo clippy --all-targets -- -D warnings)
  step "engine: test";   (cd engine && cargo test --quiet)
fi

if [ -f app/Cargo.toml ]; then
  step "app: fmt";    (cd app && cargo fmt --check)
  step "app: clippy"; (cd app && cargo clippy --all-targets -- -D warnings)
  step "app: test";   (cd app && cargo test --quiet)
  if [ -f app/package.json ]; then
    step "app: frontend install"; (cd app && { [ -d node_modules ] || npm ci --silent || npm install --silent; })
    if (cd app && node -e 'process.exit(require("./package.json").scripts?.["types:check"]?0:1)' 2>/dev/null); then
      step "app: types"; (cd app && npm run --silent types:check)
    fi
    step "app: frontend build"; (cd app && npm run --silent build)
  fi
fi

printf "\n\033[32mverify OK\033[0m\n"
