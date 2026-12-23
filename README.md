# IPFS Operator

## Build images and the chart

Install Nix with flakes enabled. Image builds and registry publishing do not
require Docker or Podman. The development shell includes the Rust toolchain,
Skopeo, Regctl, Helm, and `htpasswd`:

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
  --version 0.5.3 --namespace ipfs-operator --create-namespace
```

Both the controller and bootstrap web deployments default to two replicas.
Set `replicaCount` in your values file or pass `--set replicaCount=3` to change
both counts. Controller readiness uses `/` so standby replicas are ready;
`/health` reports leadership status.

Pushes to `main` publish versioned and `latest` multi-architecture images,
then the versioned chart, when repository variable
`DOCKERHUB_RELEASE_ENABLED=true`. Configure repository secrets
`DOCKERHUB_USERNAME` and `DOCKERHUB_TOKEN`; the token needs push access to
`wonko/ipfs-operator`, `wonko/bootstrap-web`, and `wonko/ipfs-operator-chart`.
Before building, the workflow skips the release if the `v<version>` Git tag or
any versioned image/chart tag already exists on Docker Hub. Lookup errors stop
the release. The publishing job repeats this check to protect partial job
reruns. It creates the Git tag after checking the published images and
chart. Bump the operator Cargo version for a new release; published versions
have no automatic increment. An interrupted release that published any versioned
artifact also requires a new version, so retries cannot replace that artifact.
Temporary architecture tags may remain after interrupted runs. This guard
applies to the automated release; the manual publishing commands above are not
guarded.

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

The web endpoints use HTTP basic authentication over HTTPS by default. Create
the `ipfs-operator-web-basic-auth` Secret in the chart's namespace with
`scripts/create_credentials.sh` before installing or upgrading. Existing
credentials Secrets can be reused. To allow public access, pass
`--set basicAuth.enabled=false` to Helm; this omits (or removes on upgrade) the
Envoy SecurityPolicy, and no credentials Secret is needed. This setting covers
all web routes, including `/health` and `/swarm_key`.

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

4. Create credentials (skip when `basicAuth.enabled=false`)

```sh
IPFS_OPERATOR_WEB_USERNAME=your-user ./scripts/create_credentials.sh
```

# Bootstrap cluster

./scripts/create_swarm_key.sh
kubectl apply -f bootstrap.yaml

## Local Envoy/web access with KIND

This is an alternative to the real-cluster setup above. Stock KIND has no
LoadBalancer implementation, so expose Envoy through a fixed NodePort instead:

```text
127.0.0.1:8443 -> KIND node:30443 -> Envoy Service:443 -> bootstrap-web:8080
```

This covers the operator's web endpoint only. The operator still creates
per-node IPFS LoadBalancer Services and waits for external IPs. Do not follow
the bootstrap-cluster steps on stock KIND expecting working IPFS workloads;
those need a separate LoadBalancer implementation or further operator changes.

### Create the cluster and install Envoy Gateway

Enter `nix develop` to get Helm and `htpasswd` (Apache HTTP utilities).
Install KIND, kubectl, and OpenSSL, and start a Docker or Podman runtime.
Nix image builds remain daemon-free; KIND
itself requires a container runtime. Run these commands from the repository root:

```sh
kind create cluster --name ipfs-operator --config deploy/kind/cluster.yaml
kubectl config current-context # Must show kind-ipfs-operator.
kubectl create namespace ipfs-operator
kubectl create namespace ipfs

helm upgrade --install eg oci://docker.io/envoyproxy/gateway-helm \
  --version v1.6.3 \
  --namespace envoy-gateway-system --create-namespace \
  --wait --timeout 5m
```

For Podman, run `export KIND_EXPERIMENTAL_PROVIDER=podman` before the KIND
commands so cluster creation and image loading use the same provider. Port
mappings are set when the cluster is created; they cannot be added to an
existing KIND node. Use this new cluster rather than deleting an existing
development cluster. Host port 8443 must be free; the mapping binds only to
localhost.

### Configure the local Gateway

Create the same TLS and basic-auth Secrets used by the real-cluster setup.
The credentials helper prompts for the password and creates the `{SHA}`
htpasswd format required by Envoy's basic-auth filter:

```sh
NAMESPACE=ipfs-operator ./scripts/create_certificate.sh
export IPFS_OPERATOR_WEB_USERNAME=local-user
NAMESPACE=ipfs-operator ./scripts/create_credentials.sh

kubectl apply -n ipfs-operator -f deploy/kind/envoyproxy.yaml
```

The alternate `EnvoyProxy` uses `NodePort` and patches Service port 443 to
NodePort 30443. The NodePort must equal the KIND mapping's `containerPort`.
`externalTrafficPolicy: Cluster` lets the mapped node forward to an Envoy Pod
on any node. Envoy Gateway manages the Service, so configure it through
`EnvoyProxy` rather than editing the generated Service directly.

Build the local chart and native images, then load the images into KIND. This
uses the current checkout without needing to publish a release or build the
other CPU architecture. Skopeo creates image archives without a Docker daemon.

In the tested KIND 0.31/containerd 2.2 setup with the `native` snapshotter,
`kind load image-archive` fails with
`no unpack platforms defined`. The loop below uses `ctr images import --local`
with `--snapshotter=native`, which bypasses the failing transfer importer and
targets only the new KIND node. The subshell stops on errors before installing
the chart and cleans up the temporary archives.

```sh
(
set -eu
nix build .#helm-chart --out-link result-chart
VERSION="$(nix eval --raw .#ipfs-operator.version)"
KIND_IMAGE_DIR=$(mktemp -d)
trap 'rm -rf "$KIND_IMAGE_DIR"' EXIT
for image in ipfs-operator bootstrap-web; do
  image_path=$(nix build --no-link --print-out-paths ".#oci-$image")
  nix develop .#ci --command skopeo --insecure-policy copy \
    "nix:$image_path/manifest.json" \
    "docker-archive:$KIND_IMAGE_DIR/$image.tar:docker.io/wonko/$image:$VERSION"
  "${KIND_EXPERIMENTAL_PROVIDER:-docker}" exec --privileged -i ipfs-operator-control-plane \
    ctr --namespace=k8s.io images import --local --all-platforms --digests \
    --snapshotter=native - < "$KIND_IMAGE_DIR/$image.tar"
done

helm upgrade --install ipfs-operator \
  "result-chart/ipfs-operator-chart-$VERSION.tgz" \
  --namespace ipfs-operator \
  --set gateway.envoyProxyRef=eg-kind \
  --wait --timeout 5m
)
```

For nodes using another snapshotter, replace the `exec` command in the loop with
`kind load image-archive --name ipfs-operator "$KIND_IMAGE_DIR/$image.tar"`.

Keep `--set gateway.envoyProxyRef=eg-kind` on subsequent local upgrades. The
same image tag needs a rollout after reloading rebuilt images:

```sh
kubectl -n ipfs-operator rollout restart deployment/ipfs-operator deployment/ipfs-operator-web
```

The EnvoyProxy must be in the same namespace as the Gateway. Without this setting,
the chart retains its existing default LoadBalancer behavior. The local setup
keeps HTTPS port 443, hostname `bootstrap.4amlunch.net`, and basic authentication;
no public DNS or Cloudflare change is needed.

The application images need Kubernetes TLS client support. If an older image
exits with `TlsRequired`, rebuild the images from this checkout; changing the
Gateway configuration does not fix that startup error.

### Verify local access

Wait for the Gateway and proxy, then inspect the Service using its owning-Gateway
labels rather than its generated name:

```sh
kubectl -n ipfs-operator wait gateway/eg --for=condition=Programmed --timeout=180s
ENVOY_SELECTOR='gateway.envoyproxy.io/owning-gateway-namespace=ipfs-operator,gateway.envoyproxy.io/owning-gateway-name=eg'
kubectl -n envoy-gateway-system wait pod -l "$ENVOY_SELECTOR" \
  --for=condition=Ready --timeout=180s
kubectl -n envoy-gateway-system get service -l "$ENVOY_SELECTOR" \
  -o 'jsonpath={range .items[*]}{.spec.type}{" "}{range .spec.ports[*]}{.port}{":"}{.nodePort}{" "}{end}{"\n"}{end}'
```

The Service should report `NodePort 443:30443`. Request the health endpoint:

```sh
curl --insecure --include --noproxy bootstrap.4amlunch.net \
  --resolve bootstrap.4amlunch.net:8443:127.0.0.1 \
  --user "$IPFS_OPERATOR_WEB_USERNAME" \
  https://bootstrap.4amlunch.net:8443/health
```

Enter the password created above; the expected response is HTTP 200. Omitting
`--user` should return HTTP 401. For public access, skip the credentials helper,
add `--set basicAuth.enabled=false` to the Helm install command, and omit
`--user`; the expected response is then HTTP 200 without credentials.
`--resolve` supplies the route hostname and TLS
SNI while connecting to localhost. `--insecure` is for the local test
certificate; do not copy it into production client commands.

References: [KIND NodePort mappings](https://kind.sigs.k8s.io/docs/user/configuration/#nodeport-with-port-mappings)
and [EnvoyProxy configuration](https://gateway.envoyproxy.io/v1.6/tasks/operations/customize-envoyproxy/).
