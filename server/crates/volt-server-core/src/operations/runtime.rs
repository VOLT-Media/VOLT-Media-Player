use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::warn;
use volt_model::common::time::TimestampMs;

use crate::operations::model::HostSample;
use crate::operations::service::OperationsService;

#[derive(Debug)]
pub struct OperationsRuntime {
    handles: Vec<JoinHandle<()>>,
}

impl OperationsRuntime {
    pub fn spawn(service: OperationsService, shutdown: watch::Receiver<bool>) -> Self {
        let sampler_handle = tokio::spawn(run_sampler_loop(
            service.clone(),
            shutdown.clone(),
            Duration::from_secs(service.sampling_interval_secs()),
        ));
        let flush_handle = tokio::spawn(run_flush_loop(
            service.clone(),
            shutdown.clone(),
            Duration::from_secs(service.flush_interval_secs()),
        ));
        let compaction_handle = tokio::spawn(run_compaction_loop(service, shutdown));

        Self {
            handles: vec![sampler_handle, flush_handle, compaction_handle],
        }
    }

    pub async fn wait(self) {
        for handle in self.handles {
            let _ = handle.await;
        }
    }

    pub fn into_handles(self) -> Vec<JoinHandle<()>> {
        self.handles
    }
}

async fn run_sampler_loop(
    service: OperationsService,
    mut shutdown: watch::Receiver<bool>,
    interval_duration: Duration,
) {
    let mut sampler = HostSampler::new();

    if let Err(error) = sample_once(&service, &mut sampler) {
        warn!("failed to sample host metrics on startup: {error}");
    }

    let mut interval = tokio::time::interval(interval_duration);
    loop {
        tokio::select! {
            _ = interval.tick() => {
                if let Err(error) = sample_once(&service, &mut sampler) {
                    warn!("failed to sample host metrics: {error}");
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
}

async fn run_flush_loop(
    service: OperationsService,
    mut shutdown: watch::Receiver<bool>,
    interval_duration: Duration,
) {
    let mut interval = tokio::time::interval(interval_duration);
    loop {
        tokio::select! {
            _ = interval.tick() => {
                if let Err(error) = service.flush_dirty_buckets() {
                    warn!("failed to flush metrics buckets: {error}");
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
}

async fn run_compaction_loop(service: OperationsService, mut shutdown: watch::Receiver<bool>) {
    let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        tokio::select! {
            _ = interval.tick() => {
                if let Err(error) = service.compact_and_retain() {
                    warn!("failed to compact metrics rollups: {error}");
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }
}

fn sample_once(service: &OperationsService, sampler: &mut HostSampler) -> anyhow::Result<()> {
    match sampler.sample(service.main_database_ok()) {
        Ok(sample) => {
            service.record_host_sample(sample);
            Ok(())
        }
        Err(error) => {
            service.record_sampler_error(TimestampMs::now().0);
            Err(error)
        }
    }
}

#[derive(Debug)]
struct HostSampler {
    system: System,
    disks: Disks,
    networks: Networks,
    process_sample_at: Instant,
    process_cpu_ready: bool,
}

impl HostSampler {
    fn new() -> Self {
        let refresh_kind = RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything());
        let mut system = System::new_with_specifics(refresh_kind);
        system.refresh_cpu_usage();
        system.refresh_memory();
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, process_refresh());

        Self {
            system,
            process_sample_at: Instant::now(),
            process_cpu_ready: false,
            disks: Disks::new_with_refreshed_list(),
            networks: Networks::new_with_refreshed_list(),
        }
    }

    fn sample(&mut self, database_ok: bool) -> anyhow::Result<HostSample> {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        // Avoid priming CPU counters twice in the startup interval's immediate tick.
        if self.process_sample_at.elapsed() >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL {
            self.system.refresh_processes_specifics(ProcessesToUpdate::All, true, process_refresh());
            self.process_sample_at = Instant::now();
            self.process_cpu_ready = true;
        }
        let parents = self.system.processes().iter().map(|(pid, process)| (*pid, process.parent())).collect();
        let pids = process_tree(Pid::from_u32(std::process::id()), &parents);
        let mut volt_cpu = 0.0;
        let mut volt_memory = 0_u64;
        for pid in &pids {
            if let Some(process) = self.system.process(*pid) {
                volt_cpu += f64::from(process.cpu_usage());
                volt_memory = volt_memory.saturating_add(process.memory());
            }
        }
        let volt_cpu_percent = (!pids.is_empty() && self.process_cpu_ready)
            .then(|| whole_host_cpu_percent(volt_cpu, self.system.cpus().len()));
        let volt_memory_used_bytes = (!pids.is_empty()).then_some(volt_memory);
        self.disks.refresh(true);
        self.networks.refresh(true);

        let cpu_percent = self.system.global_cpu_usage() as f64;
        let memory_used_bytes = self.system.used_memory();
        let memory_total_bytes = self.system.total_memory();
        let (disk_total_bytes, disk_available_bytes) =
            self.disks
                .iter()
                .fold((0_u64, 0_u64), |(total, available), disk| {
                    (
                        total.saturating_add(disk.total_space()),
                        available.saturating_add(disk.available_space()),
                    )
                });
        let network_rx_bytes = self.networks.iter().fold(0_u64, |total, (_, network)| {
            total.saturating_add(network.total_received())
        });
        let network_tx_bytes = self.networks.iter().fold(0_u64, |total, (_, network)| {
            total.saturating_add(network.total_transmitted())
        });

        Ok(HostSample {
            observed_at_ms: TimestampMs::now().0,
            cpu_percent,
            volt_cpu_percent,
            volt_memory_used_bytes,
            memory_used_bytes,
            memory_total_bytes,
            disk_used_bytes: disk_total_bytes.saturating_sub(disk_available_bytes),
            disk_total_bytes,
            network_rx_bytes,
            network_tx_bytes,
            database_ok,
        })
    }
}

fn process_refresh() -> ProcessRefreshKind {
    // Linux threads share their parent's memory; don't count them as extra processes.
    ProcessRefreshKind::nothing().without_tasks().with_cpu().with_memory()
}

fn whole_host_cpu_percent(process_cpu: f64, logical_cpus: usize) -> f64 {
    (process_cpu / logical_cpus.max(1) as f64).clamp(0.0, 100.0)
}

fn process_tree(root: Pid, parents: &HashMap<Pid, Option<Pid>>) -> HashSet<Pid> {
    if !parents.contains_key(&root) { return HashSet::new(); }
    let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
    for (pid, parent) in parents {
        if let Some(parent) = parent { children.entry(*parent).or_default().push(*pid); }
    }
    let mut result = HashSet::new();
    let mut pending = vec![root];
    while let Some(pid) = pending.pop() {
        if result.insert(pid) {
            pending.extend(children.get(&pid).into_iter().flatten().copied());
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use tempfile::tempdir;
    use tokio::sync::watch;

    use super::OperationsRuntime;
    use crate::config::AppConfig;
    use crate::operations::service::OperationsService;
    use crate::persistence::assembly::DatastoreAssembly;
    use crate::persistence::migrations::MigrationMode;

    #[test]
    fn includes_only_own_process_tree_and_normalizes_cpu() {
        use sysinfo::Pid;
        let p = Pid::from_u32;
        let parents = [(p(10), Some(p(1))), (p(11), Some(p(10))), (p(12), Some(p(11))),
            (p(20), Some(p(1))), (p(21), Some(p(20)))].into_iter().collect();
        assert_eq!(super::process_tree(p(10), &parents), [p(10), p(11), p(12)].into_iter().collect());
        assert!(super::process_tree(p(99), &parents).is_empty());
        assert_eq!(super::whole_host_cpu_percent(200.0, 8), 25.0);
        assert_eq!(super::whole_host_cpu_percent(1000.0, 8), 100.0);
    }

    #[test]
    fn sampler_measures_current_process_memory() -> anyhow::Result<()> {
        let sample = super::HostSampler::new().sample(true)?;
        assert!(sample.volt_memory_used_bytes.is_some_and(|bytes| bytes > 0));
        assert_eq!(sample.volt_cpu_percent, None, "CPU must warm up before it is reported");
        Ok(())
    }

    #[tokio::test]
    async fn runtime_starts_and_stops_cleanly() -> anyhow::Result<()> {
        let temp = tempdir()?;
        let mut config = AppConfig::default();
        config.database_path = temp.path().join("volt.sqlite3");
        config.metrics_sampling_interval_secs = 1;
        config.metrics_flush_interval_secs = 1;
        let datastore =
            DatastoreAssembly::connect(config.datastore_config(MigrationMode::Apply)?).await?;
        let database_location = datastore.config().safe_database_url().to_string();
        let database_path = config.database_path.clone();
        let service = OperationsService::new(
            config,
            datastore.datastore_info_store(),
            database_location,
            datastore.datastore(),
        )?;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let runtime = OperationsRuntime::spawn(service, shutdown_rx);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = shutdown_tx.send(true);
        runtime.wait().await;
        assert!(PathBuf::from(database_path).exists());
        Ok(())
    }
}
