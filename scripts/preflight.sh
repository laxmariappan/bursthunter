#!/usr/bin/env bash
# BurstHunter preflight: checks (and where safe, installs) the toolchain.
# Exit 0 = ready. Exit 1 = something Lax must fix (see message).
set -uo pipefail

ok()   { printf "  \033[32m✔\033[0m %s\n" "$1"; }
warn() { printf "  \033[33m!\033[0m %s\n" "$1"; }
fail() { printf "  \033[31m✘\033[0m %s\n" "$1"; FAILED=1; }
FAILED=0
AUTO_INSTALL="${AUTO_INSTALL:-1}"

echo "BurstHunter preflight"
OS="$(uname -s)"; ok "OS: $OS $(uname -m)"
[ "$OS" = "Darwin" ] || warn "Not macOS: Apple Photos features will be built but only fixture-tested."

# --- Git
if command -v git >/dev/null; then ok "git $(git --version | awk '{print $3}')"; else fail "git missing. Install Xcode CLT: xcode-select --install"; fi

# --- Node
# Puts an installed Node that satisfies app/package.json "engines" on PATH, if there is one.
# shellcheck disable=SC1091
. "$(dirname "$0")/node-env.sh"
NODE_ENGINES="^22.18.0 || ^24.11.0 || >=26.0.0"
if command -v node >/dev/null; then
  if bursthunter_node_ok "$(node -v)"; then ok "node $(node -v)"; else fail "node $(node -v) does not satisfy $NODE_ENGINES. Install Node 22 or 24 LTS"; fi
else fail "node missing. Install Node 22 or 24 LTS ($NODE_ENGINES)"; fi

# --- Rust (>= 1.99 per Laravel Rust docs)
if ! command -v rustup >/dev/null && [ "$AUTO_INSTALL" = "1" ]; then
  warn "rustup missing, installing (user-level, no sudo)…"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi
if command -v rustc >/dev/null; then
  RV="$(rustc --version | awk '{print $2}')"; MINOR="$(echo "$RV" | cut -d. -f2)"; MAJOR="$(echo "$RV" | cut -d. -f1)"
  if [ "$MAJOR" -gt 1 ] || [ "$MINOR" -ge 99 ]; then ok "rustc $RV"
  elif [ "$AUTO_INSTALL" = "1" ]; then
    warn "rustc $RV < 1.99, running rustup update stable…"; rustup update stable >/dev/null
    RV="$(rustc --version | awk '{print $2}')"; MINOR="$(echo "$RV" | cut -d. -f2)"
    if [ "$MINOR" -ge 99 ]; then ok "rustc $RV"; else fail "rustc $RV still < 1.99"; fi
  else fail "rustc $RV < 1.99. Run: rustup update stable"; fi
  rustup component add clippy rustfmt >/dev/null 2>&1 && ok "clippy + rustfmt"
else fail "rustc missing. Install via https://rustup.rs"; fi

# --- Laravel CLI (the new one that supports --rust)
find_laravel_rust_cli() {
  # The official install dir is checked first: it may not be on PATH, or another
  # `laravel` (Herd, PHP installer) may shadow it. Quoted reads keep paths with spaces whole.
  while IFS= read -r p; do
    [ -x "$p" ] || continue
    if "$p" new --help 2>/dev/null | grep -q -- "--rust"; then echo "$p"; return 0; fi
  done < <(printf '%s\n' "$HOME/.laravel/bin/laravel"; which -a laravel 2>/dev/null)
  return 1
}
CLI="$(find_laravel_rust_cli || true)"
if [ -z "$CLI" ] && [ "$AUTO_INSTALL" = "1" ]; then
  warn "Laravel CLI with --rust not found, installing from laravel.com…"
  curl -fsSL https://laravel.com/install.sh | LARAVEL_CLI_NO_MODIFY_PATH=1 sh
  export PATH="$HOME/.laravel/bin:$HOME/.local/bin:$PATH"
  CLI="$(find_laravel_rust_cli || true)"
fi
if [ -n "$CLI" ]; then
  ok "Laravel CLI: $CLI"
  N="$(which -a laravel 2>/dev/null | wc -l | tr -d ' ')"
  [ "$N" -gt 1 ] && warn "Multiple 'laravel' commands on PATH (Herd/PHP installer?). Use: $CLI"
  mkdir -p .bursthunter-data && echo "$CLI" > .bursthunter-data/laravel-cli-path
else
  fail "Laravel CLI with Rust support not found. Run: curl -fsSL https://laravel.com/install.sh | sh, then open a new terminal."
fi

# --- sqlite3 (handy for Photos schema inspection)
command -v sqlite3 >/dev/null && ok "sqlite3" || warn "sqlite3 missing (optional)"
# --- macOS extras
if [ "$OS" = "Darwin" ]; then
  command -v sips >/dev/null && ok "sips (HEIC conversion)" || warn "sips missing"
  command -v osascript >/dev/null && ok "osascript (Photos albums)" || warn "osascript missing"
fi

# --- Disk
FREE_GB="$(df -Pk . | awk 'NR==2{print int($4/1024/1024)}')"
if [ "$FREE_GB" -ge 10 ]; then ok "free disk ${FREE_GB} GB"; else warn "only ${FREE_GB} GB free; Rust builds are hungry"; fi

echo
if [ "$FAILED" = "0" ]; then echo "Preflight OK"; exit 0; else echo "Preflight FAILED: fix the ✘ items above"; exit 1; fi
