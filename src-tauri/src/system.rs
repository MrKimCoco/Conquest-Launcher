use sysinfo::System;

use crate::models::{HardwareInfo, JvmPreset};

pub fn recommend_for_specs(logical_cores: usize, total_ram_mb: u64) -> (u32, String, String) {
    let rec_ram = if total_ram_mb <= 4608 {
        2048
    } else if total_ram_mb <= 8704 {
        3584
    } else if total_ram_mb <= 17408 {
        6144
    } else {
        8192
    };

    if logical_cores <= 4 || total_ram_mb <= 6656 {
        (rec_ram, "low_end".to_string(), "low_end".to_string())
    } else if logical_cores >= 8 && total_ram_mb >= 12288 {
        (rec_ram, "conquest_zgc".to_string(), "high_perf".to_string())
    } else {
        (rec_ram, "modpack_g1gc".to_string(), "balanced".to_string())
    }
}

pub fn detect_hardware() -> HardwareInfo {
    let mut sys = System::new_all();
    sys.refresh_cpu_all();
    sys.refresh_memory();

    let cpus = sys.cpus();
    let cpu_brand = cpus
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Generic CPU".to_string());
    let physical_cores = sys.physical_core_count().unwrap_or(cpus.len()).max(1);
    let logical_cores = cpus.len().max(1);
    let total_ram_mb = (sys.total_memory() / (1024 * 1024)).max(1024);
    let available_ram_mb = (sys.available_memory() / (1024 * 1024)).max(512);
    let (recommended_ram_mb, recommended_preset, recommended_tier) =
        recommend_for_specs(logical_cores, total_ram_mb);

    HardwareInfo {
        cpu_brand,
        physical_cores,
        logical_cores,
        total_ram_mb,
        available_ram_mb,
        recommended_ram_mb,
        recommended_preset,
        recommended_tier,
        os_name: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

pub fn resolve_jvm_args(
    preset_str: &str,
    java_major: u32,
    ram_mb: u32,
    logical_cores: usize,
    custom_args: &str,
) -> Vec<String> {
    let safe_ram = ram_mb.clamp(512, 65536);
    let cores = logical_cores.max(1);
    let preset = JvmPreset::from_str_lossy(preset_str);
    let init_ram = if safe_ram >= 4096 {
        1024
    } else {
        safe_ram.min(512)
    };
    let mut args = vec![
        format!("-Xms{}M", init_ram),
        format!("-Xmx{}M", safe_ram),
    ];

    match preset {
        JvmPreset::LowEnd => {
            let gc_threads = (cores / 2).clamp(1, 2);
            args.extend([
                "-XX:+UseG1GC".into(),
                format!("-XX:ParallelGCThreads={gc_threads}"),
                "-XX:ConcGCThreads=1".into(),
                "-XX:+UnlockExperimentalVMOptions".into(),
                "-XX:G1NewSizePercent=15".into(),
                "-XX:G1MaxNewSizePercent=35".into(),
                "-XX:MaxGCPauseMillis=65".into(),
                "-XX:+PerfDisableSharedMem".into(),
                "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                "-Djava.net.preferIPv4Stack=true".into(),
            ]);
        }
        JvmPreset::ConquestZgc => {
            if java_major >= 25 {
                args.extend([
                    "-XX:+UseZGC".into(),
                    "-XX:+UseCompactObjectHeaders".into(),
                    "--add-modules=jdk.incubator.vector".into(),
                    "-XX:+DisableExplicitGC".into(),
                    "-XX:+PerfDisableSharedMem".into(),
                    "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                    "-XX:ZUncommitDelay=30".into(),
                    "-Djava.net.preferIPv4Stack=true".into(),
                ]);
            } else if java_major >= 21 {
                args.extend([
                    "-XX:+UseZGC".into(),
                    "-XX:+ZGenerational".into(),
                    "-XX:+DisableExplicitGC".into(),
                    "-XX:+PerfDisableSharedMem".into(),
                    "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                    "-XX:ZUncommitDelay=30".into(),
                    "-Djava.net.preferIPv4Stack=true".into(),
                ]);
            } else {
                args.extend([
                    "-XX:+UseG1GC".into(),
                    "-XX:+ParallelRefProcEnabled".into(),
                    "-XX:MaxGCPauseMillis=50".into(),
                    "-XX:+UnlockExperimentalVMOptions".into(),
                    "-XX:+DisableExplicitGC".into(),
                    "-XX:G1NewSizePercent=20".into(),
                    "-XX:G1MaxNewSizePercent=40".into(),
                    "-XX:G1HeapRegionSize=16M".into(),
                    "-XX:G1ReservePercent=15".into(),
                    "-XX:InitiatingHeapOccupancyPercent=20".into(),
                    "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                    "-XX:+PerfDisableSharedMem".into(),
                    "-Djava.net.preferIPv4Stack=true".into(),
                ]);
            }
        }
        JvmPreset::ModpackG1gc => {
            args.extend([
                "-XX:+UseG1GC".into(),
                "-XX:+ParallelRefProcEnabled".into(),
                "-XX:MaxGCPauseMillis=100".into(),
                "-XX:+UnlockExperimentalVMOptions".into(),
                "-XX:+DisableExplicitGC".into(),
                "-XX:G1NewSizePercent=25".into(),
                "-XX:G1MaxNewSizePercent=45".into(),
                "-XX:G1HeapRegionSize=16M".into(),
                "-XX:G1ReservePercent=15".into(),
                "-XX:InitiatingHeapOccupancyPercent=20".into(),
                "-XX:+PerfDisableSharedMem".into(),
                "-XX:SoftRefLRUPolicyMSPerMB=50".into(),
                "-Djava.net.preferIPv4Stack=true".into(),
            ]);
        }
        JvmPreset::Custom => {}
    }

    for token in custom_args.split_whitespace() {
        if !token.trim().is_empty() {
            args.push(token.trim().to_string());
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_core_pcs_get_low_end_preset() {
        let (ram, preset, tier) = recommend_for_specs(2, 4096);
        assert_eq!(ram, 2048);
        assert_eq!(preset, "low_end");
        assert_eq!(tier, "low_end");

        let (ram4, preset4, _) = recommend_for_specs(4, 8192);
        assert_eq!(ram4, 3584);
        assert_eq!(preset4, "low_end");
    }

    #[test]
    fn high_spec_pcs_recommend_conquest_zgc_and_safe_java_flags() {
        let (ram, preset, _) = recommend_for_specs(12, 16384);
        assert_eq!(ram, 6144);
        assert_eq!(preset, "conquest_zgc");

        let flags25 = resolve_jvm_args("conquest_zgc", 25, 6144, 12, "-DFoo=bar");
        assert!(flags25.contains(&"-XX:+UseZGC".to_string()));
        assert!(flags25.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
        assert!(flags25.contains(&"--add-modules=jdk.incubator.vector".to_string()));
        assert!(flags25.contains(&"-DFoo=bar".to_string()));

        // Fallback safely when running older Java 17 under conquest_zgc preset
        let flags17 = resolve_jvm_args("conquest_zgc", 17, 4096, 8, "");
        assert!(flags17.contains(&"-XX:+UseG1GC".to_string()));
        assert!(flags17.contains(&"-XX:+ParallelRefProcEnabled".to_string()));
        assert!(!flags17.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
    }

    #[test]
    fn resolve_jvm_args_uses_lightweight_initial_heap_without_pretouch() {
        let zgc25 = resolve_jvm_args("conquest_zgc", 25, 6144, 12, "");
        assert!(zgc25.contains(&"-Xms1024M".to_string()));
        assert!(zgc25.contains(&"-Xmx6144M".to_string()));
        assert!(zgc25.contains(&"-XX:+UseZGC".to_string()));
        assert!(zgc25.contains(&"-XX:+PerfDisableSharedMem".to_string()));
        assert!(!zgc25.contains(&"-XX:+AlwaysPreTouch".to_string()));

        let zgc21 = resolve_jvm_args("conquest_zgc", 21, 3072, 12, "");
        assert!(zgc21.contains(&"-Xms512M".to_string()));
        assert!(zgc21.contains(&"-XX:+ZGenerational".to_string()));
        assert!(!zgc21.contains(&"-XX:+AlwaysPreTouch".to_string()));

        let g17 = resolve_jvm_args("conquest_zgc", 17, 6144, 12, "");
        assert!(g17.contains(&"-Xms1024M".to_string()));
        assert!(g17.contains(&"-XX:+DisableExplicitGC".to_string()));
        assert!(g17.contains(&"-Djava.net.preferIPv4Stack=true".to_string()));
        assert!(!g17.contains(&"-XX:+AlwaysPreTouch".to_string()));
    }
}
