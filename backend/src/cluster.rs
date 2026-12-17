use std::{collections::{BTreeMap, HashMap}, time::Duration};

use axum::{http::Request, Json};
use chrono::{DateTime, Utc};
use k8s_openapi::api::core::v1::{ConfigMap, Node};
use kube::{api::ListParams, Api, Client, Config};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::{AppError, AppResult};

#[derive(Serialize)]
pub struct ClusterStatus {
    name: &'static str,
    observed_at: DateTime<Utc>,
    nodes: Vec<NodeStatus>,
    external_storage: ExternalStorage,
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
struct ProjectStorageReading {
    observed_at: DateTime<Utc>,
    used_bytes: u64,
}

#[derive(Serialize)]
struct ExternalStorage {
    nas: Option<StorageReading>,
    calypso: Option<StorageReading>,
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

pub async fn project_storage(db: &PgPool) -> AppResult<HashMap<Uuid, u64>> {
    let Ok(config) = Config::incluster() else { return Ok(HashMap::new()) };
    let Ok(client) = Client::try_from(config) else { return Ok(HashMap::new()) };
    let storage = Api::<ConfigMap>::default_namespaced(client);
    let Ok(Ok(snapshot)) = tokio::time::timeout(REQUEST_TIMEOUT, storage.get("atlas-node-storage")).await else {
        return Ok(HashMap::new());
    };
    let Some(data) = snapshot.data else { return Ok(HashMap::new()) };
    let Some(json) = data.get("projects.json") else { return Ok(HashMap::new()) };
    let readings = project_storage_readings(json, Utc::now());
    if readings.is_empty() {
        return Ok(HashMap::new());
    }
    let app_uids: Vec<_> = readings.keys().cloned().collect();
    let targets = sqlx::query_as::<_, (Uuid, String)>("SELECT project_id, app_uid FROM cd_targets WHERE app_uid = ANY($1)")
        .bind(app_uids).fetch_all(db).await?;
    Ok(targets.into_iter().filter_map(|(project, uid)| Some((project, *readings.get(&uid)?))).collect())
}

fn project_storage_readings(json: &str, now: DateTime<Utc>) -> HashMap<String, u64> {
    let readings: HashMap<String, ProjectStorageReading> = serde_json::from_str(json).unwrap_or_default();
    readings.into_iter().filter_map(|(uid, reading)| {
        recent_storage_reading(reading.observed_at, now).then_some((uid, reading.used_bytes))
    }).collect()
}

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
    Ok(Json(ClusterStatus {
        name: "Atlas",
        observed_at,
        nodes,
        external_storage: external_storage(data.as_ref(), observed_at),
    }))
}

fn external_storage(data: Option<&BTreeMap<String, String>>, now: DateTime<Utc>) -> ExternalStorage {
    let read = |key: &str| {
        let json = data?.get(key)?;
        let reading = serde_json::from_str::<StorageReading>(json).ok()?;
        valid_storage_reading(&reading, now).then_some(reading)
    };
    ExternalStorage {
        nas: read("nas.json"),
        calypso: read("calypso.json"),
    }
}

fn storage_readings(json: &str, now: DateTime<Utc>) -> HashMap<String, StorageReading> {
    let mut readings: HashMap<String, StorageReading> = serde_json::from_str(json).unwrap_or_default();
    readings.retain(|_, reading| valid_storage_reading(reading, now));
    readings
}

fn valid_storage_reading(reading: &StorageReading, now: DateTime<Utc>) -> bool {
    recent_storage_reading(reading.observed_at, now) && reading.capacity_bytes > 0 && reading.used_bytes <= reading.capacity_bytes
}

fn recent_storage_reading(observed_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    (-15..=180).contains(&now.signed_duration_since(observed_at).num_seconds())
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
    use super::{external_storage, percentage, project_storage_readings, storage_readings};
    use chrono::{TimeZone, Utc};
    use std::collections::BTreeMap;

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

    #[test]
    fn includes_current_project_storage_and_preserves_zero() {
        let now = Utc.with_ymd_and_hms(2026, 12, 17, 15, 0, 0).unwrap();
        let data = r#"{
            "measured":{"observed_at":"2026-12-17T14:59:00Z","used_bytes":8192},
            "zero":{"observed_at":"2026-12-17T15:00:00Z","used_bytes":0},
            "old":{"observed_at":"2026-12-17T14:55:00Z","used_bytes":512}
        }"#;
        let readings = project_storage_readings(data, now);
        assert_eq!(readings.len(), 2);
        assert_eq!(readings["measured"], 8192);
        assert_eq!(readings["zero"], 0);
        assert!(project_storage_readings("garbled", now).is_empty());
    }

    #[test]
    fn reads_external_storage_independently_of_k3s_and_the_other_device() {
        let now = Utc.with_ymd_and_hms(2026, 12, 16, 16, 0, 0).unwrap();
        let mut data = BTreeMap::from([
            ("readings.json".into(), "{".into()),
            ("nas.json".into(), r#"{"observed_at":"2026-12-16T15:59:50Z","used_bytes":64,"capacity_bytes":100}"#.into()),
            ("calypso.json".into(), r#"{"observed_at":"2026-12-16T15:55:00Z","used_bytes":0,"capacity_bytes":100}"#.into()),
        ]);
        let readings = external_storage(Some(&data), now);
        assert_eq!(readings.nas.unwrap().used_bytes, 64);
        assert!(readings.calypso.is_none());

        data.insert("nas.json".into(), "{".into());
        data.insert("calypso.json".into(), r#"{"observed_at":"2026-12-16T16:00:00Z","used_bytes":0,"capacity_bytes":100}"#.into());
        let readings = external_storage(Some(&data), now);
        assert!(readings.nas.is_none());
        assert_eq!(readings.calypso.unwrap().used_bytes, 0);

        let empty = external_storage(None, now);
        assert!(empty.nas.is_none() && empty.calypso.is_none());
    }
}
