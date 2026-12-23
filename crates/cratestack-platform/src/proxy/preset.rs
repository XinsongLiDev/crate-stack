//! 上游镜像预设与预设注册表。
//!
//! 内置预设覆盖 crates.io 官方源、Rust 官方 rustup 源与国内主流高校/云厂商镜像；
//! 外部 TOML 文件存在时整体替换内置预设，文件不存在则回退编译期常量。外部文件格式见
//! docs/protocols/config.md 的 proxy.presets 段。

use std::sync::Arc;

use cratestack_common::{AppError, ErrorCode};
use cratestack_config::ProxyPresetConfig;

use super::model::{ProxyProtocolType, ProxyUpstreamPresetView};

/// 单条上游预设。
#[derive(Debug, Clone)]
pub struct ProxyUpstreamPreset {
    /// 预设标识。
    pub id: String,
    /// 预设名称。
    pub name: String,
    /// 匹配的主机名列表，小写。
    pub hosts: Vec<String>,
    /// Cargo sparse index 模板，空串表示不支持。
    pub cargo_index_url: String,
    /// Cargo crate 下载模板，空串表示不支持。
    pub cargo_crates_url: String,
    /// rustup dist 模板，空串表示不支持。
    pub rustup_dist_url: String,
    /// rustup update 模板，空串表示不支持。
    pub rustup_update_url: String,
    /// 使用提示。
    pub warnings: Vec<String>,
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
            warnings: self.warnings.clone(),
        }
    }
}

/// 全部内置预设。
pub static PRESETS: std::sync::LazyLock<Vec<ProxyUpstreamPreset>> = std::sync::LazyLock::new(
    || {
        vec![
        ProxyUpstreamPreset {
            id: "rsproxy".to_owned(),
            name: "RsProxy".to_owned(),
            hosts: vec!["rsproxy.cn".to_owned()],
            cargo_index_url: "{origin}/index/".to_owned(),
            cargo_crates_url: "{origin}/api/v1/crates".to_owned(),
            rustup_dist_url: "{origin}".to_owned(),
            rustup_update_url: "{origin}/rustup".to_owned(),
            warnings: Vec::new(),
        },
        ProxyUpstreamPreset {
            id: "ustc".to_owned(),
            name: "中科大 USTC".to_owned(),
            hosts: vec!["mirrors.ustc.edu.cn".to_owned()],
            cargo_index_url: "{origin}/crates.io-index/".to_owned(),
            cargo_crates_url: "{origin}/crates.io/api/v1/crates".to_owned(),
            rustup_dist_url: "{origin}/rust-static".to_owned(),
            rustup_update_url: "{origin}/rust-static/rustup".to_owned(),
            warnings: Vec::new(),
        },
        ProxyUpstreamPreset {
            id: "tuna".to_owned(),
            name: "清华 TUNA".to_owned(),
            hosts: vec!["mirrors.tuna.tsinghua.edu.cn".to_owned()],
            cargo_index_url: "{origin}/crates.io-index/".to_owned(),
            cargo_crates_url: "https://static.crates.io/crates".to_owned(),
            rustup_dist_url: "{origin}/rustup".to_owned(),
            rustup_update_url: "{origin}/rustup/rustup".to_owned(),
            warnings: vec![
                "TUNA 的 sparse index 声明 crate 下载仍指向 static.crates.io".to_owned(),
            ],
        },
        ProxyUpstreamPreset {
            id: "aliyun".to_owned(),
            name: "阿里云".to_owned(),
            hosts: vec!["mirrors.aliyun.com".to_owned()],
            cargo_index_url: "{origin}/crates.io-index/".to_owned(),
            cargo_crates_url: "{origin}/crates/api/v1/crates".to_owned(),
            rustup_dist_url: "{origin}/rustup".to_owned(),
            rustup_update_url: "{origin}/rustup/rustup".to_owned(),
            warnings: vec![
                "阿里云 rustup dist 镜像更新滞后（实测清单日期比官方源落后数月），需要最新工具链时请改用其他镜像".to_owned(),
            ],
        },
        ProxyUpstreamPreset {
            id: "sjtu".to_owned(),
            name: "上海交大 SJTU".to_owned(),
            hosts: vec![
                "mirrors.sjtug.sjtu.edu.cn".to_owned(),
                "mirror.sjtu.edu.cn".to_owned(),
            ],
            cargo_index_url: "{origin}/crates.io-index/".to_owned(),
            cargo_crates_url: "{origin}/crates.io/crates".to_owned(),
            rustup_dist_url: "{origin}/rust-static".to_owned(),
            rustup_update_url: "{origin}/rust-static/rustup".to_owned(),
            warnings: Vec::new(),
        },
        ProxyUpstreamPreset {
            id: "nju".to_owned(),
            name: "南京大学 NJU".to_owned(),
            hosts: vec![
                "mirrors.nju.edu.cn".to_owned(),
                "mirror.nju.edu.cn".to_owned(),
            ],
            cargo_index_url: "{origin}/crates.io-index/".to_owned(),
            cargo_crates_url: "{origin}/crates.io/crates".to_owned(),
            rustup_dist_url: "{origin}/rustup".to_owned(),
            rustup_update_url: "{origin}/rustup/rustup".to_owned(),
            warnings: Vec::new(),
        },
        ProxyUpstreamPreset {
            id: "cernet".to_owned(),
            name: "CERNET 教育网".to_owned(),
            hosts: vec!["mirrors.cernet.edu.cn".to_owned()],
            cargo_index_url: "{origin}/crates.io-index/".to_owned(),
            cargo_crates_url: "{origin}/crates.io/crates".to_owned(),
            rustup_dist_url: "{origin}/rust-static".to_owned(),
            rustup_update_url: "{origin}/rust-static/rustup".to_owned(),
            warnings: vec![
                "CERNET 的 crate 下载会重定向到成员镜像（如南京大学），个别 crate 可能返回 404".to_owned(),
            ],
        },
        ProxyUpstreamPreset {
            id: "bfsu".to_owned(),
            name: "北京外国语大学 BFSU".to_owned(),
            hosts: vec!["mirrors.bfsu.edu.cn".to_owned()],
            cargo_index_url: "{origin}/crates.io-index/".to_owned(),
            cargo_crates_url: "https://static.crates.io/crates".to_owned(),
            rustup_dist_url: "https://static.rust-lang.org".to_owned(),
            rustup_update_url: "https://static.rust-lang.org/rustup".to_owned(),
            warnings: vec![
                "BFSU 不提供 rustup 镜像，crate 下载和 rustup 将使用 Rust 官方源，请确认内网可访问".to_owned(),
            ],
        },
        ProxyUpstreamPreset {
            id: "tencent".to_owned(),
            name: "腾讯云".to_owned(),
            hosts: vec!["mirrors.cloud.tencent.com".to_owned()],
            cargo_index_url: "https://index.crates.io/".to_owned(),
            cargo_crates_url: "https://static.crates.io/crates".to_owned(),
            rustup_dist_url: "{origin}/rustup".to_owned(),
            rustup_update_url: "{origin}/rustup/rustup".to_owned(),
            warnings: vec![
                "腾讯云不提供 Cargo 镜像，Cargo 将使用 crates.io 官方源，请确认内网可访问".to_owned(),
            ],
        },
        ProxyUpstreamPreset {
            id: "huawei".to_owned(),
            name: "华为云".to_owned(),
            hosts: vec!["mirrors.huaweicloud.com".to_owned()],
            cargo_index_url: "{origin}/repository/rust/crates.io-index/".to_owned(),
            cargo_crates_url: "https://static.crates.io/crates".to_owned(),
            rustup_dist_url: "{origin}/rustup".to_owned(),
            rustup_update_url: "{origin}/rustup/rustup".to_owned(),
            warnings: vec![
                "华为云镜像的 crate 制品覆盖不全（serde、tokio 等常见版本返回 404），crate 下载已回退 static.crates.io 官方源，请确认内网可访问".to_owned(),
            ],
        },
        ProxyUpstreamPreset {
            id: "zju".to_owned(),
            name: "浙江大学 ZJU".to_owned(),
            hosts: vec!["mirrors.zju.edu.cn".to_owned()],
            cargo_index_url: "{origin}/crates.io-index/".to_owned(),
            cargo_crates_url: "{origin}/crates.io".to_owned(),
            rustup_dist_url: "{origin}/rustup".to_owned(),
            rustup_update_url: "{origin}/rustup/rustup".to_owned(),
            warnings: vec![
                "ZJU 镜像响应较慢，大 crate 偶发断流，失败时请重试或改用其他镜像".to_owned(),
            ],
        },
        ProxyUpstreamPreset {
            id: "rustup-official".to_owned(),
            name: "Rust 官方 rustup".to_owned(),
            hosts: vec!["static.rust-lang.org".to_owned()],
            cargo_index_url: "https://index.crates.io/".to_owned(),
            cargo_crates_url: "https://static.crates.io/crates".to_owned(),
            rustup_dist_url: "https://static.rust-lang.org".to_owned(),
            rustup_update_url: "https://static.rust-lang.org/rustup".to_owned(),
            warnings: vec![
                "static.rust-lang.org 不提供 Cargo 镜像，Cargo 将使用 crates.io 官方源，请确认内网可访问".to_owned(),
            ],
        },
        ProxyUpstreamPreset {
            id: "crates-io".to_owned(),
            name: "crates.io 官方".to_owned(),
            hosts: vec![
                "crates.io".to_owned(),
                "index.crates.io".to_owned(),
                "static.crates.io".to_owned(),
            ],
            cargo_index_url: "https://index.crates.io/".to_owned(),
            cargo_crates_url: "https://static.crates.io/crates".to_owned(),
            rustup_dist_url: "https://static.rust-lang.org".to_owned(),
            rustup_update_url: "https://static.rust-lang.org/rustup".to_owned(),
            warnings: vec![
                "crates.io 不提供 rustup 镜像，rustup 将使用 Rust 官方源，请确认内网可访问".to_owned(),
            ],
        },
]
    },
);

/// 预设注册表。
///
/// 进程启动时由配置决定使用外部 TOML 文件还是编译期内置预设；注册表初始化后只读，
/// 通过 Arc 共享给发现、服务与路由层。
#[derive(Debug, Clone)]
pub struct ProxyPresetRegistry {
    presets: Arc<Vec<ProxyUpstreamPreset>>,
    source: ProxyPresetSource,
}

/// 预设来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyPresetSource {
    /// 编译期内置预设。
    Builtin,
    /// 外部 TOML 文件。
    External,
}

impl ProxyPresetSource {
    /// 来源名称，用于日志与文档。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::External => "external",
        }
    }
}

/// 外部预设文件的反序列化结构。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetFile {
    presets: Vec<PresetEntry>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetEntry {
    id: String,
    name: String,
    hosts: Vec<String>,
    #[serde(default)]
    cargo_index_url: String,
    #[serde(default)]
    cargo_crates_url: String,
    #[serde(default)]
    rustup_dist_url: String,
    #[serde(default)]
    rustup_update_url: String,
    #[serde(default)]
    warnings: Vec<String>,
}

impl ProxyPresetRegistry {
    /// 使用编译期内置预设。
    pub fn builtin() -> Self {
        Self {
            presets: Arc::new(PRESETS.clone()),
            source: ProxyPresetSource::Builtin,
        }
    }

    /// 从外部 TOML 文件加载预设。
    pub fn from_file(path: &std::path::Path) -> Result<Self, AppError> {
        let text = std::fs::read_to_string(path).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportJsonInvalid,
                format!("读取代理镜像预设外部文件失败: {}", path.display()),
            )
            .with_source(error)
        })?;
        let parsed: PresetFile = toml::from_str(&text).map_err(|error| {
            AppError::with_message(
                ErrorCode::CargoExportJsonInvalid,
                format!("解析代理镜像预设外部文件失败: {}", path.display()),
            )
            .with_source(error)
        })?;
        let presets = parsed
            .presets
            .into_iter()
            .map(PresetEntry::into_preset)
            .collect::<Vec<_>>();
        Self::validated(presets, ProxyPresetSource::External)
    }

    /// 按配置加载：文件存在则读外部，否则回退内置。
    pub fn load(config: &ProxyPresetConfig) -> Result<Self, AppError> {
        let Some(path) = config.effective_external_path() else {
            return Ok(Self::builtin());
        };
        let path = std::path::Path::new(path);
        if !path.is_file() {
            tracing::info!(
                path = %path.display(),
                "代理镜像预设外部文件不存在，使用内置预设"
            );
            return Ok(Self::builtin());
        }
        let registry = Self::from_file(path)?;
        tracing::info!(
            path = %path.display(),
            count = registry.len(),
            "代理镜像预设加载完成"
        );
        Ok(registry)
    }

    /// 校验并构造注册表。
    fn validated(
        presets: Vec<ProxyUpstreamPreset>,
        source: ProxyPresetSource,
    ) -> Result<Self, AppError> {
        if presets.is_empty() {
            return Err(AppError::with_message(
                ErrorCode::CargoExportJsonInvalid,
                "代理镜像预设不能为空",
            ));
        }
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for preset in &presets {
            if !seen.insert(preset.id.as_str()) {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportJsonInvalid,
                    format!("代理镜像预设 id 重复: {}", preset.id),
                ));
            }
            if preset.cargo_index_url.is_empty()
                || preset.cargo_crates_url.is_empty()
                || preset.rustup_dist_url.is_empty()
                || preset.rustup_update_url.is_empty()
            {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportJsonInvalid,
                    format!(
                        "代理镜像预设必须同时提供 Cargo 和 rustup 四个端点: {}",
                        preset.id
                    ),
                ));
            }
            if preset.hosts.is_empty() {
                return Err(AppError::with_message(
                    ErrorCode::CargoExportJsonInvalid,
                    format!("代理镜像预设缺少主机名: {}", preset.id),
                ));
            }
        }
        Ok(Self {
            presets: Arc::new(presets),
            source,
        })
    }

    /// 预设来源。
    pub fn source(&self) -> ProxyPresetSource {
        self.source
    }

    /// 预设数量。
    pub fn len(&self) -> usize {
        self.presets.len()
    }

    /// 是否没有任何预设。
    pub fn is_empty(&self) -> bool {
        self.presets.is_empty()
    }

    /// 全部预设。
    pub fn presets(&self) -> &[ProxyUpstreamPreset] {
        &self.presets
    }

    /// 按主机名查找预设，支持子域后缀匹配。
    pub fn find(&self, host: &str) -> Option<&ProxyUpstreamPreset> {
        let lowered = host.trim().to_ascii_lowercase();
        if lowered.is_empty() {
            return None;
        }
        self.presets.iter().find(|preset| {
            preset.hosts.iter().any(|candidate| {
                lowered == *candidate || lowered.ends_with(&format!(".{candidate}"))
            })
        })
    }

    /// 列出全部预设视图。
    pub fn list_views(&self) -> Vec<ProxyUpstreamPresetView> {
        self.presets
            .iter()
            .map(ProxyUpstreamPreset::to_view)
            .collect()
    }
}

impl PresetEntry {
    fn into_preset(self) -> ProxyUpstreamPreset {
        ProxyUpstreamPreset {
            id: self.id.trim().to_owned(),
            name: self.name.trim().to_owned(),
            hosts: self
                .hosts
                .into_iter()
                .map(|host| host.trim().to_ascii_lowercase())
                .filter(|host| !host.is_empty())
                .collect(),
            cargo_index_url: self.cargo_index_url.trim().to_owned(),
            cargo_crates_url: self.cargo_crates_url.trim().to_owned(),
            rustup_dist_url: self.rustup_dist_url.trim().to_owned(),
            rustup_update_url: self.rustup_update_url.trim().to_owned(),
            warnings: self
                .warnings
                .into_iter()
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_lookup_matches_subdomains() {
        let registry = ProxyPresetRegistry::builtin();
        assert_eq!(
            registry.find("rsproxy.cn").map(|preset| preset.id.as_str()),
            Some("rsproxy")
        );
        assert_eq!(
            registry
                .find("mirror.rsproxy.cn")
                .map(|preset| preset.id.as_str()),
            Some("rsproxy")
        );
        assert!(registry.find("example.com").is_none());
    }

    #[test]
    fn preset_protocol_types_cover_both() {
        let registry = ProxyPresetRegistry::builtin();
        assert_eq!(
            registry
                .find("rsproxy.cn")
                .map(ProxyUpstreamPreset::protocol_types),
            Some(vec![1, 2])
        );
    }

    #[test]
    fn external_presets_replace_builtin() {
        let registry = ProxyPresetRegistry::validated(
            vec![ProxyUpstreamPreset {
                id: "internal".to_owned(),
                name: "内网镜像".to_owned(),
                hosts: vec!["mirror.internal".to_owned()],
                cargo_index_url: "{origin}/index/".to_owned(),
                cargo_crates_url: "{origin}/api/v1/crates".to_owned(),
                rustup_dist_url: "{origin}".to_owned(),
                rustup_update_url: "{origin}/rustup".to_owned(),
                warnings: Vec::new(),
            }],
            ProxyPresetSource::External,
        )
        .expect("registry should build");
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.source(), ProxyPresetSource::External);
        assert!(registry.find("rsproxy.cn").is_none());
        assert!(registry.find("mirror.internal").is_some());
    }

    #[test]
    fn builtin_presets_cover_verified_mirrors() {
        let registry = ProxyPresetRegistry::builtin();
        let ids: Vec<&str> = registry
            .presets()
            .iter()
            .map(|preset| preset.id.as_str())
            .collect();
        // 顺序即默认优先级：国内低延迟镜像在前，官方源兜底在后。
        assert_eq!(
            ids,
            vec![
                "rsproxy",
                "ustc",
                "tuna",
                "aliyun",
                "sjtu",
                "nju",
                "cernet",
                "bfsu",
                "tencent",
                "huawei",
                "zju",
                "rustup-official",
                "crates-io",
            ],
            "内置预设顺序变化需同步文档与测试"
        );
    }

    #[test]
    fn builtin_preset_templates_are_normalizable() {
        for preset in ProxyPresetRegistry::builtin().presets() {
            let origin = preset.base_url();
            let index = preset.cargo_index_url.replace("{origin}", &origin);
            assert!(
                super::super::discovery::normalize_base_url(&index).is_ok(),
                "预设 {} 的 Cargo index 模板不可归一化: {index}",
                preset.id
            );
            let crates = preset.cargo_crates_url.replace("{origin}", &origin);
            assert!(
                super::super::discovery::normalize_cargo_crates_url(&crates).is_some(),
                "预设 {} 的 Cargo crate 下载模板不受支持: {crates}",
                preset.id
            );
        }
    }

    #[test]
    fn duplicate_preset_id_is_rejected() {
        let entry = || ProxyUpstreamPreset {
            id: "dup".to_owned(),
            name: "重复".to_owned(),
            hosts: vec!["dup.example".to_owned()],
            cargo_index_url: "{origin}/index/".to_owned(),
            cargo_crates_url: "{origin}/api/v1/crates".to_owned(),
            rustup_dist_url: "{origin}".to_owned(),
            rustup_update_url: "{origin}/rustup".to_owned(),
            warnings: Vec::new(),
        };
        let error =
            ProxyPresetRegistry::validated(vec![entry(), entry()], ProxyPresetSource::External)
                .expect_err("duplicate id should fail");
        assert!(error.to_string().contains("id 重复"));
    }
}
