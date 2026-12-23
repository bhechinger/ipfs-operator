"""Check the packaged chart, including upgrade-sensitive names and selectors."""

import json
import subprocess
import sys
import tarfile

import yaml


archive, version = sys.argv[1:]
with tarfile.open(archive) as package:
    chart = yaml.safe_load(package.extractfile("ipfs-operator-chart/Chart.yaml"))
    assert chart["name"] == "ipfs-operator-chart"
    assert chart["version"] == version
    assert chart["appVersion"] == version
    config = json.load(package.extractfile("ipfs-operator-chart/files/ipfs-config.json"))
    assert all(not value for value in config.get("Identity", {}).values())

subprocess.run(["helm", "lint", archive], check=True)


def render(*overrides):
    output = subprocess.check_output(
        ["helm", "template", "test", archive, "--namespace", "ipfs-operator", *overrides],
        text=True,
    )
    documents = [document for document in yaml.safe_load_all(output) if document]
    return documents


def check_deployments(documents, name, controller_tag, web_tag, replicas=2):
    deployments = {
        item["metadata"]["name"]: item for item in documents if item["kind"] == "Deployment"
    }
    assert set(deployments) == {name, f"{name}-web"}
    policy = next(item for item in documents if item["kind"] == "SecurityPolicy")
    assert policy["metadata"] == {"name": f"{name}-web", "namespace": "ipfs-operator"}
    assert policy["spec"] == {
        "targetRefs": [{
            "group": "gateway.networking.k8s.io",
            "kind": "HTTPRoute",
            "name": f"{name}-web",
        }],
        "basicAuth": {"users": {"name": "ipfs-operator-web-basic-auth"}},
    }
    for suffix, repository, tag in [
        ("", "ipfs-operator", controller_tag),
        ("-web", "bootstrap-web", web_tag),
    ]:
        deployment = deployments[name + suffix]
        assert deployment["spec"]["replicas"] == replicas
        selector = {"app": name + suffix}
        assert deployment["spec"]["selector"]["matchLabels"] == selector
        pod = deployment["spec"]["template"]
        assert all(pod["metadata"]["labels"][key] == value for key, value in selector.items())
        assert pod["metadata"]["annotations"]["kubectl.kubernetes.io/default-container"] == "ipfs-operator"
        container = pod["spec"]["containers"][0]
        assert container["name"] == "ipfs-operator"
        assert container["image"] == f"docker.io/wonko/{repository}:{tag}"
        assert container["readinessProbe"]["httpGet"]["path"] == ("/health" if suffix else "/")


documents = render()
check_deployments(documents, "ipfs-operator", version, version)
for replicas in [0, 3]:
    check_deployments(
        render("--set", f"replicaCount={replicas}"),
        "ipfs-operator",
        version,
        version,
        replicas,
    )
public_documents = render("--set", "basicAuth.enabled=false")
assert public_documents == [item for item in documents if item["kind"] != "SecurityPolicy"]
resources = {(item["kind"], item["metadata"]["name"]) for item in documents}
for kind in ["Service", "ServiceAccount", "ClusterRole", "ClusterRoleBinding"]:
    for name in ["ipfs-operator", "ipfs-operator-web"]:
        assert (kind, name) in resources, (kind, name)
assert ("HTTPRoute", "ipfs-operator-web") in resources
crd = next(item for item in documents if item["kind"] == "CustomResourceDefinition")
assert crd["metadata"]["name"] == "ipfsnodes.4amlunch.net"
assert crd["spec"]["group"] == "4amlunch.net"

gateway = next(item for item in documents if item["kind"] == "Gateway")
assert "infrastructure" not in gateway["spec"]
infrastructure = {
    "parametersRef": {
        "group": "gateway.envoyproxy.io",
        "kind": "EnvoyProxy",
        "name": "eg-kind",
    }
}
kind_documents = render("--set", "gateway.envoyProxyRef=eg-kind")
for default, local in zip(documents, kind_documents, strict=True):
    expected = default
    if default["kind"] == "Gateway":
        expected = default | {"spec": default["spec"] | {"infrastructure": infrastructure}}
    assert local == expected, default["kind"]

check_deployments(
    render("--set", "nameOverride=custom,version=controller-test,images.web.tag=web-test"),
    "custom",
    "controller-test",
    "web-test",
)
check_deployments(render("--set", "tracing.enabled=true"), "ipfs-operator", f"otel-{version}", version)
print("Packaged chart versions, CRD, defaults, overrides, and resource names passed")
