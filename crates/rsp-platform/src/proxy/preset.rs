//! 内置上游镜像预设。
//!
//! 与 Java 版 proxy-upstream-presets.yml 的 11 条预设保持一致；Rust 侧改为编译期
//! 常量，避免引入 YAML 解析依赖。新增预设必须同步 docs/protocols/api.md。

use super::model::{ProxyProtocolType, ProxyUpstreamPresetView};

/// 单条上游预设。
#[derive(Debug, Clone)]
pub struct ProxyUpstreamPreset {
    /// 预设标识。
    pub id: &'static str,
    /// 预设名称。
    pub name: &'static str,
    /// 匹配的主机名列表，小写。
    pub hosts: &'static [&'static str],
    /// Cargo sparse index 模板，空串表示不支持。
    pub cargo_index_url: &'static str,
    /// Cargo crate 下载模板，空串表示不支持。
    pub cargo_crates_url: &'static str,
    /// rustup dist 模板，空串表示不支持。
    pub rustup_dist_url: &'static str,
    /// rustup update 模板，空串表示不支持。
    pub rustup_update_url: &'static str,
    /// 使用提示。
    pub warnings: &'static [&'static str],
}

impl ProxyUpstreamPreset {
    /// 是否支持 Cargo 协议。
    pub const fn supports_cargo(&self) -> bool {
        !self.cargo_index_url.is_empty() || !self.cargo_crates_url.is_empty()
    }

    /// 是否支持 rustup 协议。
    pub const fn supports_rustup(&self) -> bool {
        !self.rustup_dist_url.is_empty() || !self.rustup_update_url.is_empty()
    }

    /// 支持的协议类型列表。
    pub fn protocol_types(&self) -> Vec<i32> {
        let mut types = Vec::with_capacity(2);
        if self.supports_cargo() {
            types.push(ProxyProtocolType::Cargo.code());
        }
        if self.supports_rustup() {
            types.push(ProxyProtocolType::Rustup.code());
        }
        types
    }

    /// 默认基础地址，取首个主机。
    pub fn base_url(&self) -> String {
        match self.hosts.first() {
            Some(host) => format!("https://{host}"),
            None => String::new(),
        }
    }

    /// 转换为对外视图。
    pub fn to_view(&self) -> ProxyUpstreamPresetView {
        ProxyUpstreamPresetView {
            id: self.id.to_owned(),
            name: self.name.to_owned(),
            base_url: self.base_url(),
            protocol_types: self.protocol_types(),
        }
    }
}

/// 全部内置预设。
pub static PRESETS: &[ProxyUpstreamPreset] = &[
    ProxyUpstreamPreset {
        id: "rsproxy",
        name: "RsProxy",
        hosts: &["rsproxy.cn"],
        cargo_index_url: "{origin}/index/",
        cargo_crates_url: "{origin}/api/v1/crates",
        rustup_dist_url: "{origin}",
        rustup_update_url: "{origin}/rustup",
        warnings: &[],
    },
    ProxyUpstreamPreset {
        id: "crates-io",
        name: "crates.io 官方",
        hosts: &["crates.io", "index.crates.io", "static.crates.io"],
        cargo_index_url: "https://index.crates.io/",
        cargo_crates_url: "https://static.crates.io/crates",
        rustup_dist_url: "https://static.rust-lang.org",
        rustup_update_url: "https://static.rust-lang.org/rustup",
        warnings: &["crates.io 不提供 rustup 镜像，rustup 将使用 Rust 官方源，请确认内网可访问"],
    },
    ProxyUpstreamPreset {
        id: "rustup-official",
        name: "Rust 官方 rustup",
        hosts: &["static.rust-lang.org"],
        cargo_index_url: "https://index.crates.io/",
        cargo_crates_url: "https://static.crates.io/crates",
        rustup_dist_url: "https://static.rust-lang.org",
        rustup_update_url: "https://static.rust-lang.org/rustup",
        warnings: &[
            "static.rust-lang.org 不提供 Cargo 镜像，Cargo 将使用 crates.io 官方源，请确认内网可访问",
        ],
    },
    ProxyUpstreamPreset {
        id: "tuna",
        name: "清华 TUNA",
        hosts: &["mirrors.tuna.tsinghua.edu.cn"],
        cargo_index_url: "{origin}/crates.io-index/",
        cargo_crates_url: "https://static.crates.io/crates",
        rustup_dist_url: "{origin}/rustup",
        rustup_update_url: "{origin}/rustup/rustup",
        warnings: &["TUNA 的 sparse index 声明 crate 下载仍指向 static.crates.io"],
    },
    ProxyUpstreamPreset {
        id: "ustc",
        name: "中科大 USTC",
        hosts: &["mirrors.ustc.edu.cn"],
        cargo_index_url: "{origin}/crates.io-index/",
        cargo_crates_url: "{origin}/crates.io/api/v1/crates",
        rustup_dist_url: "{origin}/rust-static",
        rustup_update_url: "{origin}/rust-static/rustup",
        warnings: &[],
    },
    ProxyUpstreamPreset {
        id: "sjtu",
        name: "上海交大 SJTU",
        hosts: &["mirrors.sjtug.sjtu.edu.cn"],
        cargo_index_url: "{origin}/crates.io-index/",
        cargo_crates_url: "{origin}/crates.io/crates/{crate}/{crate}-{version}.crate",
        rustup_dist_url: "{origin}/rust-static",
        rustup_update_url: "{origin}/rust-static/rustup",
        warnings: &[],
    },
    ProxyUpstreamPreset {
        id: "aliyun",
        name: "阿里云",
        hosts: &["mirrors.aliyun.com"],
        cargo_index_url: "{origin}/crates.io-index/",
        cargo_crates_url: "{origin}/crates/api/v1/crates",
        rustup_dist_url: "{origin}/rustup",
        rustup_update_url: "{origin}/rustup/rustup",
        warnings: &[],
    },
    ProxyUpstreamPreset {
        id: "huawei",
        name: "华为云",
        hosts: &["mirrors.huaweicloud.com"],
        cargo_index_url: "{origin}/repository/rust/crates.io-index/",
        cargo_crates_url: "{origin}/rust/crates",
        rustup_dist_url: "{origin}/rustup",
        rustup_update_url: "{origin}/rustup/rustup",
        warnings: &["华为云镜像目录可能调整，保存前请测试 Cargo crates 端点"],
    },
    ProxyUpstreamPreset {
        id: "nju",
        name: "南京大学 NJU",
        hosts: &["mirrors.nju.edu.cn", "mirror.nju.edu.cn"],
        cargo_index_url: "{origin}/crates.io-index/",
        cargo_crates_url: "{origin}/crates.io/crates/{crate}/{crate}-{version}.crate",
        rustup_dist_url: "{origin}/rustup",
        rustup_update_url: "{origin}/rustup/rustup",
        warnings: &[],
    },
    ProxyUpstreamPreset {
        id: "bfsu",
        name: "北京外国语大学 BFSU",
        hosts: &["mirrors.bfsu.edu.cn"],
        cargo_index_url: "{origin}/crates.io-index/",
        cargo_crates_url: "https://static.crates.io/crates",
        rustup_dist_url: "https://static.rust-lang.org",
        rustup_update_url: "https://static.rust-lang.org/rustup",
        warnings: &[
            "BFSU 不提供 rustup 镜像，crate 下载和 rustup 将使用 Rust 官方源，请确认内网可访问",
        ],
    },
    ProxyUpstreamPreset {
        id: "tencent",
        name: "腾讯云",
        hosts: &["mirrors.cloud.tencent.com"],
        cargo_index_url: "https://index.crates.io/",
        cargo_crates_url: "https://static.crates.io/crates",
        rustup_dist_url: "{origin}/rustup",
        rustup_update_url: "{origin}/rustup/rustup",
        warnings: &["腾讯云不提供 Cargo 镜像，Cargo 将使用 crates.io 官方源，请确认内网可访问"],
    },
];

/// 按主机名查找预设，支持子域后缀匹配。
pub fn find(host: &str) -> Option<&'static ProxyUpstreamPreset> {
    let lowered = host.trim().to_ascii_lowercase();
    if lowered.is_empty() {
        return None;
    }
    PRESETS.iter().find(|preset| {
        preset
            .hosts
            .iter()
            .any(|candidate| lowered == *candidate || lowered.ends_with(&format!(".{candidate}")))
    })
}

/// 列出全部预设视图。
pub fn list_views() -> Vec<ProxyUpstreamPresetView> {
    PRESETS.iter().map(ProxyUpstreamPreset::to_view).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_lookup_matches_subdomains() {
        assert_eq!(find("rsproxy.cn").map(|preset| preset.id), Some("rsproxy"));
        assert_eq!(
            find("mirror.rsproxy.cn").map(|preset| preset.id),
            Some("rsproxy")
        );
        assert!(find("example.com").is_none());
    }

    #[test]
    fn preset_protocol_types_cover_both() {
        let rsproxy = find("rsproxy.cn");
        assert_eq!(
            rsproxy.map(ProxyUpstreamPreset::protocol_types),
            Some(vec![1, 2])
        );
    }
}
