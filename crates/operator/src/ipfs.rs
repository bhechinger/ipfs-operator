use std::collections::BTreeMap;

use kube::Client;
use operator_common::{
    Error,
    types::configmap::{self, get_data},
};
use serde_json::Value;
use tracing::{info, instrument};

use crate::identity::Identities;

#[instrument(skip(client, identities))]
pub async fn generate_config(
    client: Client,
    name: &str,
    identities: Identities,
    external_addrs: BTreeMap<String, String>,
    bootstrap_list: Vec<String>,
    labels: BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, Error> {
    let conf = get_data(
        client.clone(),
        "default-ipfs-config",
        client.default_namespace(),
    )
    .await?;

    if !conf.contains_key("config") {
        return Err(Error::ConfigMapError(
            "ConfigMap missing data at key 'config'".to_string(),
        ));
    }

    let mut configs: BTreeMap<String, String> = BTreeMap::new();

    for (idx, id) in identities.ids {
        let mut config: Value = serde_json::from_str(conf["config"].as_str())?;
        config["Identity"]["PeerID"] = Value::String(id.peer_id);
        config["Identity"]["PrivKey"] = Value::String(id.priv_key);
        let external_addr = external_addrs
            .get(&idx)
            .ok_or(Error::ExternalAddressMissing(format!(
                "{idx} doesn't exist"
            )))?;
        config["Addresses"]["Announce"] = Value::Array(vec![Value::String(format!(
            "/ip4/{external_addr}/tcp/4001"
        ))]);
        config["Bootstrap"] = Value::Array(
            bootstrap_list
                .iter()
                .map(|x| Value::String(x.to_string()))
                .collect(),
        );
        config["AutoConf"]["Enabled"] = Value::Bool(false);
        config["Routing"]["Type"] = Value::String("dht".to_string());
        config["AutoTLS"]["Enabled"] = Value::Bool(false);
        config["Swarm"]["Transports"]["Network"]["Websocket"] = Value::Bool(false);
        config["DNS"]["Resolvers"] = Value::Null;
        config["Routing"]["DelegatedRouters"] = Value::Array(vec![]);
        config["Ipns"]["DelegatedPublishers"] = Value::Array(vec![]);

        configs.insert(idx, serde_json::to_string_pretty(&config)?);
    }

    info!("bootstrap_list: {bootstrap_list:?}");
    Ok(configs)
}

#[instrument(skip(identities))]
pub async fn get_bootstrap_list(
    identities: Identities,
    external_addrs: BTreeMap<String, String>,
) -> Result<Vec<String>, Error> {
    if identities.len() != external_addrs.len() {
        return Err(Error::ConfigMapError(
            "Number of identities and external addresses do not match".to_string(),
        ));
    }

    let mut bootstrap_list: Vec<String> = Vec::new();

    for (idx, id) in identities.ids.iter() {
        let external_addr = external_addrs
            .get(idx)
            .ok_or(Error::ExternalAddressMissing(format!(
                "{idx} doesn't exist"
            )))?;
        bootstrap_list.push(format!("/ip4/{external_addr}/tcp/4001/ipfs/{}", id.peer_id));
    }

    Ok(bootstrap_list)
}

#[instrument(skip(client))]
pub async fn copy_default_startup_scripts(
    client: Client,
    name: &str,
    namespace: &str,
    labels: BTreeMap<String, String>,
) -> Result<(), Error> {
    let scripts = get_data(
        client.clone(),
        "default-startup-scripts",
        client.default_namespace(),
    )
    .await?;

    if !scripts.contains_key("start_ipfs") || !scripts.contains_key("entrypoint.sh") {
        return Err(Error::ConfigMapError(
            "ConfigMap missing data at key 'start_ipfs' or 'entrypoint.sh'".to_string(),
        ));
    }

    configmap::deploy(
        client.clone(),
        &format!("{name}-startup-scripts"),
        namespace,
        scripts,
        labels,
    )
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Request, Response};
    use kube::client::Body;
    use serde_json::json;
    use tower_test::mock;

    #[tokio::test]
    async fn defaults_use_operator_namespace_and_copies_use_workload_namespace() {
        let (service, mut handle) = mock::pair::<Request<Body>, Response<Body>>();
        let client = Client::new(service, "custom-operator");
        let requests = tokio::spawn(async move {
            for (method, path, data) in [
                (
                    "GET",
                    "/api/v1/namespaces/custom-operator/configmaps/default-ipfs-config",
                    json!({"config": "{}"}),
                ),
                (
                    "GET",
                    "/api/v1/namespaces/custom-operator/configmaps/default-startup-scripts",
                    json!({"start_ipfs": "start", "entrypoint.sh": "entrypoint"}),
                ),
                (
                    "PATCH",
                    "/api/v1/namespaces/ipfs/configmaps/bootstrap-startup-scripts",
                    json!({"start_ipfs": "start", "entrypoint.sh": "entrypoint"}),
                ),
            ] {
                let (request, response) = handle.next_request().await.unwrap();
                assert_eq!(request.method(), method);
                assert_eq!(request.uri().path(), path);
                response.send_response(
                    Response::builder()
                        .body(Body::from(
                            serde_json::to_vec(&json!({
                                "apiVersion": "v1",
                                "kind": "ConfigMap",
                                "metadata": {},
                                "data": data,
                            }))
                            .unwrap(),
                        ))
                        .unwrap(),
                );
            }
        });

        generate_config(
            client.clone(),
            "bootstrap",
            Identities {
                ids: BTreeMap::new(),
            },
            BTreeMap::new(),
            Vec::new(),
            BTreeMap::new(),
        )
        .await
        .unwrap();
        copy_default_startup_scripts(client, "bootstrap", "ipfs", BTreeMap::new())
            .await
            .unwrap();
        requests.await.unwrap();
    }
}
