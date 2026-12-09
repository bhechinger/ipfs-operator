#!/usr/bin/env bash

set -euo pipefail

if [ $# -lt 1 ] || [ $# -gt 2 ] || [[ ! $1 =~ ^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,127}$ ]]; then
    echo "Usage: $0 <tag> [ipfs-operator|bootstrap-web]" >&2
    exit 1
fi

BIN=${2:-ipfs-operator}
case "$BIN" in
  ipfs-operator|bootstrap-web) ;;
  *) echo "Unknown component: $BIN" >&2; exit 1 ;;
esac

if [ "$BIN" = "ipfs-operator" ]; then
  crd=$(mktemp charts/ipfs-operator/templates/.crd.XXXXXX)
  trap 'rm -f "$crd"' EXIT
  nix run .#crdgen > "$crd"
  mv "$crd" charts/ipfs-operator/templates/ipfsnodes.4amlunch.net.yaml
fi

nix run ".#oci-multiarch-$BIN.copyToRegistry" -- "docker.io/wonko/$BIN:$1"
