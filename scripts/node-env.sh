#!/usr/bin/env bash
# Puts a Node that satisfies app/package.json "engines" first on PATH, for this process only.
# Uses versions that are already installed: installs nothing and changes no default.
#   Source from a bash script:  . scripts/node-env.sh
#   Or prefix one command:      scripts/node-env.sh <command> [args...]

bursthunter_node_ok() { # $1: a version such as v22.23.1
  local major minor
  IFS=. read -r major minor _ <<<"${1#v}"
  case "$major" in
    22) [ "$minor" -ge 18 ] ;;
    24) [ "$minor" -ge 11 ] ;;
    *) [ "${major:-0}" -ge 26 ] ;;
  esac
}

bursthunter_use_node() {
  local current dir version major minor patch key best="" best_key=0
  current="$(node -v 2>/dev/null || true)"
  if [ -n "$current" ] && bursthunter_node_ok "$current"; then return 0; fi

  for dir in \
    "$HOME/Library/Application Support/Herd/config/nvm/versions/node"/* \
    "${NVM_DIR:-$HOME/.nvm}/versions/node"/*; do
    [ -x "$dir/bin/node" ] || continue
    version="$("$dir/bin/node" -v 2>/dev/null)" || continue
    bursthunter_node_ok "$version" || continue
    IFS=. read -r major minor patch <<<"${version#v}"
    key=$((major * 1000000 + minor * 1000 + ${patch%%-*}))
    if [ "$key" -gt "$best_key" ]; then best="$dir/bin"; best_key="$key"; fi
  done

  if [ -n "$best" ]; then
    export PATH="$best:$PATH"
  else
    echo "node-env: no installed Node satisfies app/package.json engines; using ${current:-none}" >&2
  fi
}

bursthunter_use_node

if [ "${BASH_SOURCE[0]}" = "$0" ]; then exec "$@"; fi
