#!/usr/bin/env bash

if [ $# -eq 0 ]; then
    echo "Usage: $0 <tag>"
    exit 1
fi

BIN=${2:-ipfs-operator}

if [ ${BIN} = "ipfs-operator" ]; then
  cargo run --bin crdgen 2> /dev/null > charts/ipfs-operator/templates/ipfsnodes.4amlunch.net.yaml
  podman -c remote-dev build --target ipfs-operator -t docker.io/wonko/ipfs-operator:${1} .
  podman -c remote-dev push docker.io/wonko/ipfs-operator:${1}
elif [ ${BIN} = "bootstrap-web" ]; then
  podman -c remote-dev build --target bootstrap-web -t docker.io/wonko/bootstrap-web:${1} .
  podman -c remote-dev push docker.io/wonko/bootstrap-web:${1}
fi
