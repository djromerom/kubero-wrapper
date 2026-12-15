use std::{collections::HashMap, time::Duration};

use axum::{http::Request, Json};
use chrono::{DateTime, Utc};
use k8s_openapi::api::core::v1::{ConfigMap, Node};
use kube::{api::ListParams, Api, Client, Config};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

#[derive(Serialize)]
pub struct ClusterStatus {
    name: &'static str,
    observed_at: DateTime<Utc>,
    nodes: Vec<NodeStatus>,
}

#[derive(Serialize)]
struct NodeStatus {
    name: String,
    role: &'static str,
    architecture: String,
    ready: bool,
    cpu_percent: Option<u8>,
    memory_percent: Option<u8>,
    storage_percent: Option<u8>,
    storage: Option<StorageReading>,
}

#[derive(Clone, Deserialize, Serialize)]
struct StorageReading {
    observed_at: DateTime<Utc>,
    used_bytes: u64,
    capacity_bytes: u64,
}

#[derive(Deserialize)]
struct NodeMetricsList {
    items: Vec<NodeMetrics>,
}

#[derive(Deserialize)]
struct NodeMetrics {
    metadata: k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta,
    timestamp: DateTime<Utc>,
    usage: HashMap<String, String>,
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

pub async fn status() -> AppResult<Json<ClusterStatus>> {
    let client = Config::incluster()
        .map_err(|_| unavailable())
        .and_then(|config| Client::try_from(config).map_err(|_| unavailable()))?;
    let nodes: Api<Node> = Api::all(client.clone());
    let storage: Api<ConfigMap> = Api::default_namespaced(client.clone());
    let params = ListParams::default();
    let metrics_request = Request::get("/apis/metrics.k8s.io/v1beta1/nodes")
        .body(Vec::new()).map_err(|_| unavailable())?;
    let (nodes, metrics, storage) = tokio::join!(
        tokio::time::timeout(REQUEST_TIMEOUT, nodes.list(&params)),
        tokio::time::timeout(REQUEST_TIMEOUT, client.request::<NodeMetricsList>(metrics_request)),
        tokio::time::timeout(REQUEST_TIMEOUT, storage.get("atlas-node-storage")),
    );
    let nodes = nodes.map_err(|_| unavailable())?.map_err(|error| {
        tracing::warn!(%error, "Atlas could not list Kubernetes nodes");
        unavailable()
    })?;
    let observed_at = Utc::now();
    let data = storage.ok().and_then(Result::ok).and_then(|snapshot| snapshot.data);
    let readings = data.as_ref().and_then(|data| data.get("readings.json"))
        .map(|json| storage_readings(json, observed_at)).unwrap_or_default();
    let metrics: HashMap<_, _> = match metrics {
        Ok(Ok(metrics)) => metrics.items.into_iter().filter_map(|item| {
            let age = observed_at.signed_duration_since(item.timestamp).num_seconds();
            let name = item.metadata.name.as_ref()?.clone();
            (-15..=120).contains(&age).then_some((name, item))
        }).collect(),
        _ => HashMap::new(),
    };
    let mut nodes: Vec<_> = nodes.items.into_iter().filter_map(|node| {
        let name = node.metadata.name.clone()?;
        let status = node.status.as_ref();
        let statistics = metrics.get(&name);
        let percent = |resource: &str| {
            let used = statistics?.usage.get(resource)?;
            let total = &status?.capacity.as_ref()?.get(resource)?.0;
            percentage(used, total)
        };
        let control_plane = node.metadata.labels.as_ref().is_some_and(|labels| {
            labels.contains_key("node-role.kubernetes.io/control-plane")
                || labels.contains_key("node-role.kubernetes.io/master")
        });
        let storage = readings.get(&name).cloned();
        Some(NodeStatus {
            name,
            role: if control_plane { "Control plane" } else { "Worker" },
            architecture: status.and_then(|status| status.node_info.as_ref())
                .map(|info| info.architecture.to_ascii_uppercase()).unwrap_or_default(),
            ready: status.and_then(|status| status.conditions.as_deref())
                .is_some_and(|conditions| conditions.iter().any(|entry| entry.type_ == "Ready" && entry.status == "True")),
            cpu_percent: percent("cpu"),
            memory_percent: percent("memory"),
            storage_percent: storage.as_ref().map(|value| {
                (100.0 * value.used_bytes as f64 / value.capacity_bytes as f64).round() as u8
            }),
            storage,
        })
    }).collect();
    nodes.sort_by(|a, b| (a.role, &a.name).cmp(&(b.role, &b.name)));
    Ok(Json(ClusterStatus { name: "Atlas", observed_at, nodes }))
}

fn storage_readings(json: &str, now: DateTime<Utc>) -> HashMap<String, StorageReading> {
    let mut readings: HashMap<String, StorageReading> = serde_json::from_str(json).unwrap_or_default();
    readings.retain(|_, reading| {
        let age = now.signed_duration_since(reading.observed_at).num_seconds();
        (-15..=180).contains(&age) && reading.capacity_bytes > 0 && reading.used_bytes <= reading.capacity_bytes
    });
    readings
}

fn unavailable() -> AppError {
    AppError::ServiceUnavailable("No se pudo leer el estado de los nodos de Atlas.".into())
}

fn percentage(used: &str, total: &str) -> Option<u8> {
    let used = quantity(used)?;
    let total = quantity(total)?;
    if total <= 0.0 {
        return None;
    }
    Some((used * 100.0 / total).round().clamp(0.0, 100.0) as u8)
}

fn quantity(value: &str) -> Option<f64> {
    let suffixes = [
        ("Ki", 1024_f64), ("Mi", 1024_f64.powi(2)), ("Gi", 1024_f64.powi(3)),
        ("Ti", 1024_f64.powi(4)), ("Pi", 1024_f64.powi(5)), ("Ei", 1024_f64.powi(6)),
        ("n", 1e-9), ("u", 1e-6), ("m", 0.001), ("k", 1e3), ("M", 1e6),
        ("G", 1e9), ("T", 1e12), ("P", 1e15), ("E", 1e18),
    ];
    let (number, multiplier) = suffixes.iter().find_map(|(suffix, multiplier)| {
        value.strip_suffix(*suffix).map(|number| (number, *multiplier))
    }).unwrap_or((value, 1.0));
    let quantity = number.parse::<f64>().ok()? * multiplier;
    (quantity.is_finite() && quantity >= 0.0).then_some(quantity)
}

#[cfg(test)]
mod tests {
    use super::{percentage, storage_readings};
    use chrono::{TimeZone, Utc};

    #[test]
    fn compares_cpu_and_memory_using_kubernetes_quantities() {
        assert_eq!(percentage("250000000n", "4"), Some(6));
        assert_eq!(percentage("1500m", "4"), Some(38));
        assert_eq!(percentage("524288Ki", "2Gi"), Some(25));
        assert_eq!(percentage("1.5e3", "3k"), Some(50));
        assert_eq!(percentage("6", "4"), Some(100));
        assert_eq!(percentage("x", "4"), None);
        assert_eq!(percentage("1", "0"), None);
    }

    #[test]
    fn ignores_expired_or_invalid_storage_samples() {
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 16, 0, 0).unwrap();
        let data = r#"{
            "k3s-maia":{"observed_at":"2026-12-15T16:00:00Z","used_bytes":0,"capacity_bytes":100},
            "k3s-atlas":{"observed_at":"2026-12-15T15:59:30Z","used_bytes":30,"capacity_bytes":100},
            "old":{"observed_at":"2026-12-15T15:56:00Z","used_bytes":10,"capacity_bytes":100},
            "invalid":{"observed_at":"2026-12-15T16:00:00Z","used_bytes":101,"capacity_bytes":100}
        }"#;
        let readings = storage_readings(data, now);
        assert_eq!(readings.len(), 2);
        assert_eq!(readings["k3s-maia"].used_bytes, 0);
        assert_eq!(readings["k3s-atlas"].used_bytes, 30);
    }
}
