# IPFS Operator

## Build images and the chart

Install Nix with flakes enabled. Image builds and registry publishing do not
require Docker or Podman. The development shell includes the Rust toolchain,
Skopeo, Regctl, and Helm:

```sh
nix develop
nix build .#oci-ipfs-operator --out-link result-operator
nix build .#oci-bootstrap-web --out-link result-web
nix build .#helm-chart --out-link result-chart
```

The image packages above target the current Linux architecture. To build an
image containing both Linux amd64 and arm64:

```sh
nix build .#oci-multiarch-ipfs-operator --out-link result-multiarch
```

Nix must have a builder for both `x86_64-linux` and `aarch64-linux`, either
locally or through its configured remote builders. The local publishing script
uses the same builders; it no longer uses the Podman `remote-dev` connection.
GitHub Actions builds each architecture on a native Ubuntu runner.

Authenticate with a Docker Hub access token, then publish both architectures
under a development tag:

```sh
nix develop
skopeo login docker.io --username wonko
./scripts/remote-build.sh dev-test
./scripts/remote-build.sh dev-test bootstrap-web
```

For `ipfs-operator`, the script also regenerates the source chart's CRD. Chart
packaging generates its own CRD in a temporary directory, using the checked-in
IPFS defaults. `scripts/build-chart.sh` remains a separate Podman-based helper
for refreshing those defaults; release builds do not run it.

The published chart is named `ipfs-operator-chart`; its source remains under
`charts/ipfs-operator`. Existing Kubernetes resource names stay `ipfs-operator`
and `ipfs-operator-web`. The packaged chart's version and appVersion come from
`crates/operator/Cargo.toml`, and both default image tags match that version.
To publish the chart manually:

```sh
nix develop
nix build .#helm-chart --out-link result-chart
VERSION="$(nix eval --raw .#ipfs-operator.version)"
helm registry login registry-1.docker.io --username wonko
helm push "result-chart/ipfs-operator-chart-$VERSION.tgz" oci://registry-1.docker.io/wonko
```

Install or upgrade from Docker Hub:

```sh
helm upgrade --install ipfs-operator \
  oci://registry-1.docker.io/wonko/ipfs-operator-chart \
  --version 0.5.2 --namespace ipfs-operator --create-namespace
```

Pushes to `main` publish versioned and `latest` multi-architecture images,
then the versioned chart, when repository variable
`DOCKERHUB_RELEASE_ENABLED=true`. Configure repository secrets
`DOCKERHUB_USERNAME` and `DOCKERHUB_TOKEN`; the token needs push access to
`wonko/ipfs-operator`, `wonko/bootstrap-web`, and `wonko/ipfs-operator-chart`.
The workflow creates the `v<version>` Git tag after checking the published
images and chart. Bump the operator Cargo version for a new release; published
versions have no automatic increment. Interrupted releases may leave temporary
architecture tags, and retrying an existing version can replace its artifacts.

PRs build and check both architectures and the chart without registry access.
Run the local checks with:

```sh
nix build --no-link .#checks.x86_64-linux.image-ipfs-operator \
  .#checks.x86_64-linux.image-bootstrap-web \
  .#checks.x86_64-linux.helm-chart .#checks.x86_64-linux.local-build
```

## Deploy supporting services

The operator chart, its shared ConfigMaps, Gateway, and secrets live in
`ipfs-operator`. Managed IPFS workloads live in `ipfs`; the separate Envoy
Gateway controller lives in `envoy-gateway-system`.

The setup scripts default to `ipfs-operator`. If you install the chart in another
namespace, set `NAMESPACE` to that namespace when running them. The controller
reads shared ConfigMaps from its own Pod namespace; when running outside the
cluster, it uses the namespace of the active kubeconfig context.

1. IPFS Operator Namespaces

```
kubectl create namespace ipfs-operator
kubectl create namespace ipfs
```

2. Deploy pull secret

```
./scripts/create_pull_secret.sh
```

2. Envoy Gateway

```
helm install \
  eg oci://docker.io/envoyproxy/gateway-helm \
  --version v1.6.3 \
  --namespace envoy-gateway-system \
  --create-namespace
```

4. After deploying Envoy get the external IP and update cloudflare

```
kubectl -n ipfs-operator get gateway/eg -o jsonpath='{.status.addresses[0].value}'
```

3. Create certificate

```
./scripts/create_certificate.sh
```

4. Create credentials

```
IPFS_OPERATOR_WEB_USERNAME=your-user ./scripts/create_credentials.sh
```

# Bootstrap cluster

./scripts/create_swarm_key.sh
kubectl apply -f bootstrap.yaml
