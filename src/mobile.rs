//! スマホ/タブレット向けの追加情報: 機種・SoC・GPU・コアの最大周波数。
//! 端末が公開している値(Android の `getprop`、sysfs、あれば `vulkaninfo`)を読むだけで、
//! 取れない項目は空のままにする(型番からの推測はしない)。root 不要。端末の制限で読めない項目がある。

use std::process::Command;
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MobileInfo {
    pub device: String,
    pub soc: String,
    /// 見つかった GPU の手がかり(出所つき)。
    pub gpu: Vec<(&'static str, String)>,
    /// (最大周波数 MHz, コア数)。
    pub clusters: Vec<(u32, usize)>,
}

impl MobileInfo {
    pub fn summary(&self) -> String {
        let mut s = String::new();
        if !self.device.is_empty() {
            s.push_str(&format!("device: {}\n", self.device));
        }
        if !self.soc.is_empty() {
            s.push_str(&format!("soc: {}\n", self.soc));
        }
        if !self.clusters.is_empty() {
            let c: Vec<String> = self.clusters.iter().map(|(mhz, n)| format!("{mhz} MHz x{n}")).collect();
            s.push_str(&format!("max clock: {}\n", c.join(", ")));
        }
        for (source, value) in &self.gpu {
            s.push_str(&format!("gpu ({source}): {value}\n"));
        }
        if !self.device.is_empty() && self.gpu.is_empty() {
            s.push_str("gpu: unknown (端末の制限で読めません)\n");
        }
        s
    }

    pub fn to_json(&self) -> String {
        fn esc(s: &str) -> String {
            s.chars().filter(|c| !c.is_control()).collect::<String>().replace('\\', "\\\\").replace('"', "\\\"")
        }
        let gpu: Vec<String> = self.gpu.iter().map(|(s, v)| format!("{{\"source\":\"{s}\",\"value\":\"{}\"}}", esc(v))).collect();
        let clusters: Vec<String> = self.clusters.iter().map(|(m, n)| format!("{{\"max_mhz\":{m},\"count\":{n}}}")).collect();
        format!("{{\"device\":\"{}\",\"soc\":\"{}\",\"gpu\":[{}],\"clusters\":[{}]}}", esc(&self.device), esc(&self.soc), gpu.join(","), clusters.join(","))
    }
}

fn run(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn join(parts: &[String]) -> String {
    parts.iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" ")
}

/// kHz の一覧を (MHz, コア数) にまとめる(速い順)。
fn group_clocks(khz: &[u32]) -> Vec<(u32, usize)> {
    let mut out: Vec<(u32, usize)> = Vec::new();
    for mhz in khz.iter().map(|k| k / 1000) {
        match out.iter_mut().find(|g| g.0 == mhz) {
            Some(g) => g.1 += 1,
            None => out.push((mhz, 1)),
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

/// `vulkaninfo --summary` の deviceName を取り出す(ソフトウェア描画は除く)。
fn vulkan_devices(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == "deviceName").map(|(_, v)| v.trim().to_string()))
        .filter(|n| !n.to_ascii_lowercase().contains("llvmpipe"))
        .collect()
}

fn detect() -> MobileInfo {
    if !cfg!(target_os = "android") {
        return MobileInfo::default();
    }
    let prop = |name: &str| run("/system/bin/getprop", &[name]);
    let mut info = MobileInfo {
        device: join(&[prop("ro.product.manufacturer"), prop("ro.product.model"), format!("(Android {})", prop("ro.build.version.release"))]),
        soc: join(&[prop("ro.soc.manufacturer"), prop("ro.soc.model")]),
        ..MobileInfo::default()
    };
    if info.soc.is_empty() {
        info.soc = prop("ro.board.platform");
    }
    let sources: [(&'static str, String); 4] = [
        ("adreno", read("/sys/class/kgsl/kgsl-3d0/gpu_model")),
        ("mali", read("/sys/class/misc/mali0/device/gpuinfo")),
        ("egl driver", prop("ro.hardware.egl")),
        ("vulkan driver", prop("ro.hardware.vulkan")),
    ];
    info.gpu = sources.into_iter().filter(|(_, v)| !v.is_empty()).collect();
    info.gpu.extend(vulkan_devices(&run("vulkaninfo", &["--summary"])).into_iter().map(|n| ("vulkaninfo", n)));
    let khz: Vec<u32> = (0..64).filter_map(|i| read(&format!("/sys/devices/system/cpu/cpu{i}/cpufreq/cpuinfo_max_freq")).parse().ok()).collect();
    info.clusters = group_clocks(&khz);
    info
}

/// 端末の情報(初回のみ調べてキャッシュ)。Android 以外では空。
pub fn mobile() -> &'static MobileInfo {
    static INFO: OnceLock<MobileInfo> = OnceLock::new();
    INFO.get_or_init(detect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks_are_grouped_fastest_first() {
        assert_eq!(group_clocks(&[2_000_000, 2_000_000, 2_600_000]), vec![(2600, 1), (2000, 2)]);
    }

    #[test]
    fn software_vulkan_is_ignored() {
        let t = "GPU0:\n\tdeviceName         = Adreno (TM) 710\nGPU1:\n\tdeviceName = llvmpipe (LLVM)\n";
        assert_eq!(vulkan_devices(t), vec!["Adreno (TM) 710".to_string()]);
    }

    #[test]
    fn json_and_summary_escape_and_report_unknown_gpu() {
        let i = MobileInfo { device: "A \"b\"".into(), ..Default::default() };
        assert!(i.to_json().contains("A \\\"b\\\""));
        assert!(i.summary().contains("gpu: unknown"));
        assert_eq!(MobileInfo::default().summary(), "");
    }
}
