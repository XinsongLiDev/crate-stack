//! rustup 同步范围与受限 channel manifest。
//!
//! 同步任务只下载选中的目标/组件文件，通道提升时按实际下载范围校验最小安装闭包，
//! 并生成只声明范围内组件的派生 manifest。原始 manifest 始终保留在快照上。

use std::collections::{BTreeSet, HashSet};

use cratestack_common::{AppError, ErrorCode};

/// 提升范围：完整快照。
pub const CHANNEL_SCOPE_FULL: i32 = 0;
/// 提升范围：仅同步任务选中的文件。
pub const CHANNEL_SCOPE_SELECTED: i32 = 1;

/// 生成范围校验与派生 manifest 所需的包文件描述。
#[derive(Debug, Clone, Copy)]
pub struct ScopeFile<'a> {
    pub package_name: &'a str,
    pub host_triple: Option<&'a str>,
    pub target_triple: Option<&'a str>,
}

impl<'a> ScopeFile<'a> {
    fn target_key(&self) -> Option<&'a str> {
        self.target_triple
            .or(self.host_triple)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

/// 规范化请求中的提升范围；缺省仍为完整快照。
pub fn normalize_scope_kind(scope_kind: Option<i32>) -> Result<i32, AppError> {
    match scope_kind.unwrap_or(CHANNEL_SCOPE_FULL) {
        CHANNEL_SCOPE_FULL | CHANNEL_SCOPE_SELECTED => Ok(scope_kind.unwrap_or(CHANNEL_SCOPE_FULL)),
        _ => Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "仅支持按完整快照或同步范围提升 channel",
        )),
    }
}

/// 按任务选择与最小安装闭包挑选文件下标。
///
/// 完整模式返回全部文件。选择模式下总是补齐 host 基础包（rust/rustc/cargo/rust-std）、
/// 每个非通配 target 的 rust-std，以及显式组件的匹配文件；组件列表为空表示不限制组件，
/// 会包含所选平台的全部可用组件以及通配 target（如 rust-src）的包。
pub fn select_file_indices(
    files: &[ScopeFile<'_>],
    hosts: &[String],
    targets: &[String],
    components: &[String],
    sync_mode: i32,
    full_mode: i32,
) -> Vec<usize> {
    if sync_mode == full_mode {
        return (0..files.len()).collect();
    }
    let host_values: BTreeSet<String> = hosts
        .iter()
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty())
        .collect();
    let target_values: BTreeSet<String> = targets
        .iter()
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty())
        .collect();
    let discovered_hosts: BTreeSet<String> = files
        .iter()
        .filter(|file| file.package_name.eq_ignore_ascii_case("rust"))
        .filter_map(|file| file.target_key())
        .filter(|value| *value != "*")
        .map(str::to_lowercase)
        .collect();
    let closure_hosts = if !host_values.is_empty() {
        host_values.clone()
    } else if !target_values.is_empty() {
        target_values.clone()
    } else {
        discovered_hosts
    };
    let mut closure: BTreeSet<(String, String)> = BTreeSet::new();
    for host in &closure_hosts {
        for package in ["rust", "rustc", "cargo", "rust-std"] {
            closure.insert((package.to_owned(), host.clone()));
        }
    }
    for target in &target_values {
        closure.insert(("rust-std".to_owned(), target.clone()));
    }
    files
        .iter()
        .enumerate()
        .filter(|(_, file)| {
            let target = file.target_key().unwrap_or("").to_lowercase();
            let pair = (file.package_name.to_lowercase(), target.clone());
            if closure.contains(&pair) {
                return true;
            }
            if !component_matches(file.package_name, components) {
                return false;
            }
            if host_values.is_empty() && target_values.is_empty() {
                return true;
            }
            if target == "*" {
                return true;
            }
            host_values.contains(&target) || target_values.contains(&target)
        })
        .map(|(index, _)| index)
        .collect()
}

/// 按选中文件集合判断最小安装闭包缺项，返回形如 rustc@&lt;triple&gt; 的清单。
pub fn missing_closure_packages(selected: &[(String, String)]) -> Vec<String> {
    let pairs: BTreeSet<(String, String)> = selected
        .iter()
        .map(|(package, target)| (package.to_lowercase(), target.to_lowercase()))
        .collect();
    let mut hosts: BTreeSet<String> = pairs
        .iter()
        .filter(|(package, target)| package == "rust" && target != "*")
        .map(|(_, target)| target.clone())
        .collect();
    if hosts.is_empty() {
        hosts = pairs
            .iter()
            .filter(|(package, target)| (package == "rustc" || package == "cargo") && target != "*")
            .map(|(_, target)| target.clone())
            .collect();
    }
    let mut required: BTreeSet<(String, String)> = BTreeSet::new();
    for host in &hosts {
        for package in ["rust", "rustc", "cargo", "rust-std"] {
            required.insert((package.to_owned(), host.clone()));
        }
    }
    for (package, target) in &pairs {
        if !target.is_empty() && target != "*" && package != "rust-src" && package != "rust-docs" {
            required.insert(("rust-std".to_owned(), target.clone()));
        }
    }
    required
        .into_iter()
        .filter(|pair| !pairs.contains(pair))
        .map(|(package, target)| format!("{package}@{target}"))
        .collect()
}

fn component_matches(package_name: &str, components: &[String]) -> bool {
    if components.is_empty() {
        return true;
    }
    let package = package_name.to_lowercase();
    if components
        .iter()
        .any(|value| value.trim().to_lowercase() == package)
    {
        return true;
    }
    match package.strip_suffix("-preview") {
        Some(base) => components
            .iter()
            .any(|value| value.trim().to_lowercase() == base),
        None => false,
    }
}

/// 用原始 manifest 生成限定平台范围的派生 manifest。
///
/// selected 是 (package_name, target_triple) 集合；派生清单保留这些平台上的全部组件
/// 元数据以及通配 target `*` 的包，供客户端在需要时按需请求并回源缓存；只裁剪未选中
/// 平台的 target，并同步裁剪 components/extensions 引用、profiles 与 renames，避免
/// 保留指向已裁剪包的 rename 导致 rustup 校验 manifest 失败。
pub fn build_scoped_manifest(
    source: &str,
    selected: &[(String, String)],
) -> Result<String, AppError> {
    let selected_platforms: HashSet<String> = selected
        .iter()
        .filter_map(|(_, target)| {
            let target = target.trim();
            (!target.is_empty() && target != "*").then(|| target.to_owned())
        })
        .collect();
    let mut root: toml::Value = toml::from_str(source).map_err(|error| {
        AppError::with_message(
            ErrorCode::CargoExportJsonInvalid,
            "rustup manifest 无法解析",
        )
        .with_source(error)
    })?;
    let pkg = root
        .get_mut("pkg")
        .and_then(toml::Value::as_table_mut)
        .ok_or_else(|| {
            AppError::with_message(
                ErrorCode::CargoRepositoryZipMissingEntry,
                "rustup manifest 缺少 pkg 段",
            )
        })?;
    let package_names: Vec<String> = pkg.keys().cloned().collect();
    let mut allowed_references: HashSet<(String, String)> = HashSet::new();
    // 先按平台裁剪 target，并记录保留的 (package, target) 供后续引用过滤使用。
    // 选中平台上未缓存/未选中/available=false 的组件都保留元数据：客户端仍可查询并
    // 按需拉取（如 rust-analyzer），只有不在选中平台的 target 才被裁掉。
    for package_name in &package_names {
        let Some(package) = pkg
            .get_mut(package_name)
            .and_then(toml::Value::as_table_mut)
        else {
            continue;
        };
        let Some(targets) = package
            .get_mut("target")
            .and_then(toml::Value::as_table_mut)
        else {
            continue;
        };
        let target_names: Vec<String> = targets.keys().cloned().collect();
        for target_name in &target_names {
            let retained = target_name == "*" || selected_platforms.contains(target_name);
            if !retained {
                targets.remove(target_name);
                continue;
            }
            allowed_references.insert((package_name.clone(), target_name.clone()));
        }
    }
    for package_name in &package_names {
        let Some(package) = pkg
            .get_mut(package_name)
            .and_then(toml::Value::as_table_mut)
        else {
            continue;
        };
        let Some(targets) = package
            .get_mut("target")
            .and_then(toml::Value::as_table_mut)
        else {
            continue;
        };
        let target_names: Vec<String> = targets.keys().cloned().collect();
        for target_name in &target_names {
            let Some(target) = targets
                .get_mut(target_name)
                .and_then(toml::Value::as_table_mut)
            else {
                continue;
            };
            filter_references(target, "components", &allowed_references);
            filter_references(target, "extensions", &allowed_references);
        }
    }
    pkg.retain(|_, value| {
        value
            .as_table()
            .and_then(|table| table.get("target"))
            .and_then(toml::Value::as_table)
            .is_some_and(|targets| !targets.is_empty())
    });
    if pkg.is_empty() {
        return Err(AppError::with_message(
            ErrorCode::ValidationFailed,
            "rustup 同步范围没有可写入 manifest 的包",
        ));
    }
    let available_names: HashSet<String> = pkg.keys().cloned().collect();
    if let Some(profiles) = root.get_mut("profiles").and_then(toml::Value::as_table_mut) {
        let minimal: Vec<toml::Value> = profiles
            .get("minimal")
            .and_then(toml::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| {
                        item.as_str()
                            .is_some_and(|name| available_names.contains(name))
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let keys: Vec<String> = profiles.keys().cloned().collect();
        for key in keys {
            let Some(items) = profiles.get_mut(&key).and_then(toml::Value::as_array_mut) else {
                continue;
            };
            items.retain(|item| {
                item.as_str()
                    .is_some_and(|name| available_names.contains(name))
            });
            if key == "default" && items.is_empty() {
                *items = minimal.clone();
            }
        }
    }
    if let Some(renames) = root.get_mut("renames").and_then(toml::Value::as_table_mut) {
        renames.retain(|_, value| {
            value
                .as_table()
                .and_then(|table| table.get("to"))
                .and_then(toml::Value::as_str)
                .is_some_and(|target| available_names.contains(target))
        });
    }
    toml::to_string_pretty(&root).map_err(|error| {
        AppError::with_message(ErrorCode::InternalError, "生成 rustup 范围 manifest 失败")
            .with_source(error)
    })
}

fn filter_references(
    target: &mut toml::map::Map<String, toml::Value>,
    field: &str,
    selected: &HashSet<(String, String)>,
) {
    let Some(items) = target.get_mut(field).and_then(toml::Value::as_array_mut) else {
        return;
    };
    items.retain(|item| {
        let Some(table) = item.as_table() else {
            return false;
        };
        let package = table.get("pkg").and_then(toml::Value::as_str).unwrap_or("");
        let target = table
            .get("target")
            .and_then(toml::Value::as_str)
            .unwrap_or("");
        selected.contains(&(package.to_owned(), target.to_owned()))
    });
}
#[cfg(test)]
mod tests {
    use super::*;

    fn file<'a>(package: &'a str, triple: &'a str) -> ScopeFile<'a> {
        ScopeFile {
            package_name: package,
            host_triple: Some(triple),
            target_triple: None,
        }
    }

    #[test]
    fn selected_scope_always_includes_host_closure_and_wildcard_components() {
        let files = vec![
            file("rust", "x86_64-unknown-linux-gnu"),
            file("rustc", "x86_64-unknown-linux-gnu"),
            file("cargo", "x86_64-unknown-linux-gnu"),
            file("rust-std", "x86_64-unknown-linux-gnu"),
            file("rust-std", "aarch64-unknown-linux-gnu"),
            ScopeFile {
                package_name: "rust-src",
                host_triple: None,
                target_triple: Some("*"),
            },
        ];
        let selected = select_file_indices(
            &files,
            &["x86_64-unknown-linux-gnu".to_owned()],
            &["x86_64-unknown-linux-gnu".to_owned()],
            &["rust-src".to_owned()],
            2,
            1,
        );
        assert_eq!(selected, vec![0, 1, 2, 3, 5]);
    }

    #[test]
    fn unrestricted_components_select_all_platform_packages_and_wildcard() {
        let files = vec![
            file("rust", "x86_64-unknown-linux-gnu"),
            file("rustc", "x86_64-unknown-linux-gnu"),
            file("cargo", "x86_64-unknown-linux-gnu"),
            file("rust-std", "x86_64-unknown-linux-gnu"),
            file("rust-docs", "x86_64-unknown-linux-gnu"),
            ScopeFile {
                package_name: "rust-src",
                host_triple: None,
                target_triple: Some("*"),
            },
            file("rust-std", "aarch64-unknown-linux-gnu"),
        ];
        let selected = select_file_indices(
            &files,
            &["x86_64-unknown-linux-gnu".to_owned()],
            &["x86_64-unknown-linux-gnu".to_owned()],
            &[],
            2,
            1,
        );
        assert_eq!(selected, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn closure_reports_missing_host_and_target_rust_std() {
        let missing = missing_closure_packages(&[
            ("rust".to_owned(), "x86_64-unknown-linux-gnu".to_owned()),
            (
                "rust-std".to_owned(),
                "aarch64-unknown-linux-gnu".to_owned(),
            ),
        ]);
        assert_eq!(
            missing,
            vec![
                "cargo@x86_64-unknown-linux-gnu",
                "rust-std@x86_64-unknown-linux-gnu",
                "rustc@x86_64-unknown-linux-gnu",
            ]
        );
    }

    #[test]
    fn scoped_manifest_keeps_all_components_on_selected_platforms() {
        let source = r#"
[profiles]
minimal = ["rustc", "cargo"]
default = ["rust", "rust-docs"]

[pkg.rust]
version = "1.79.0"
date = "2024-06-13"

[pkg.rust.target.x86_64-unknown-linux-gnu]
available = true
components = [
  { pkg = "rustc", target = "x86_64-unknown-linux-gnu" },
  { pkg = "rust-src", target = "*" },
]

[pkg.rust.target.aarch64-unknown-linux-gnu]
available = true

[pkg.rustc]
version = "1.79.0"

[pkg.rustc.target.x86_64-unknown-linux-gnu]
available = true

[pkg.rust-src]
version = "1.79.0"

[pkg.rust-src.target."*"]
available = true

[pkg.rust-docs]
version = "1.79.0"

[pkg.rust-docs.target.x86_64-unknown-linux-gnu]
available = true

[pkg.rust-analyzer-preview]
version = "1.79.0"

[pkg.rust-analyzer-preview.target.x86_64-unknown-linux-gnu]
available = true
"#;
        let selected = vec![
            ("rust".to_owned(), "x86_64-unknown-linux-gnu".to_owned()),
            ("rustc".to_owned(), "x86_64-unknown-linux-gnu".to_owned()),
            ("rust-src".to_owned(), "*".to_owned()),
        ];
        let manifest = build_scoped_manifest(source, &selected).expect("派生 manifest");
        assert!(manifest.contains("rustc"));
        assert!(manifest.contains("rust-src"));
        // 选中平台上的未缓存/未选中组件仍保留元数据，客户端可按需拉取。
        assert!(manifest.contains("rust-docs"));
        assert!(manifest.contains("rust-analyzer-preview"));
        assert!(manifest.contains("x86_64-unknown-linux-gnu"));
        assert!(!manifest.contains("aarch64-unknown-linux-gnu"));
        let parsed: toml::Value = toml::from_str(&manifest).expect("TOML 合法");
        assert!(
            parsed["profiles"]["default"]
                .as_array()
                .is_some_and(|items| {
                    items.iter().any(|item| item.as_str() == Some("rust"))
                        && items.iter().any(|item| item.as_str() == Some("rust-docs"))
                })
        );
    }

    #[test]
    fn scoped_manifest_prunes_renames_for_removed_packages() {
        let source = r#"
[pkg.rust]
version = "1.101.0"

[pkg.rust.target.x86_64-unknown-linux-gnu]
available = true
components = [
  { pkg = "clippy-preview", target = "x86_64-unknown-linux-gnu" },
]

[pkg.clippy-preview]
version = "1.101.0"

[pkg.clippy-preview.target.x86_64-unknown-linux-gnu]
available = true

[pkg.enzyme-preview]
version = "1.101.0"

[pkg.enzyme-preview.target.aarch64-unknown-linux-gnu]
available = true

[renames.clippy]
to = "clippy-preview"

[renames.enzyme]
to = "enzyme-preview"
"#;
        let selected = vec![
            ("rust".to_owned(), "x86_64-unknown-linux-gnu".to_owned()),
            (
                "clippy-preview".to_owned(),
                "x86_64-unknown-linux-gnu".to_owned(),
            ),
        ];
        let manifest = build_scoped_manifest(source, &selected).expect("派生 manifest");
        let parsed: toml::Value = toml::from_str(&manifest).expect("TOML 合法");
        let renames = parsed["renames"].as_table().expect("renames 表");
        assert!(renames.contains_key("clippy"));
        assert!(!renames.contains_key("enzyme"));
        assert!(!manifest.contains("enzyme-preview"));
    }

    #[test]
    fn scoped_manifest_keeps_unavailable_component_metadata_on_selected_platform() {
        let source = r#"
[pkg.rust]
version = "1.101.0"

[pkg.rust.target.x86_64-pc-windows-msvc]
available = true
extensions = [
  { pkg = "enzyme-preview", target = "x86_64-pc-windows-msvc" },
]

[pkg.enzyme-preview]
version = "1.101.0"

[pkg.enzyme-preview.target.x86_64-pc-windows-msvc]
available = false

[pkg.enzyme-preview.target.x86_64-unknown-linux-gnu]
available = true

[renames.enzyme]
to = "enzyme-preview"
"#;
        let selected = vec![("rust".to_owned(), "x86_64-pc-windows-msvc".to_owned())];
        let manifest = build_scoped_manifest(source, &selected).expect("派生 manifest");
        let parsed: toml::Value = toml::from_str(&manifest).expect("TOML 合法");
        assert_eq!(
            parsed["pkg"]["enzyme-preview"]["target"]["x86_64-pc-windows-msvc"]["available"],
            toml::Value::Boolean(false)
        );
        assert!(
            parsed
                .get("renames")
                .and_then(toml::Value::as_table)
                .is_some_and(|renames| renames.contains_key("enzyme"))
        );
        assert!(
            parsed["pkg"]["rust"]["target"]["x86_64-pc-windows-msvc"]["extensions"]
                .as_array()
                .is_some_and(|items| items.len() == 1)
        );
        assert!(!manifest.contains("x86_64-unknown-linux-gnu"));
    }
}
