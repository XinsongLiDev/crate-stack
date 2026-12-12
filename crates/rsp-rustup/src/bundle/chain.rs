//! 版本链选择规则与匹配逻辑。

use super::*;

/// 版本链规则。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustupVersionChainRule {
    /// 精确版本。
    pub version: String,
    /// 是否全量。
    pub full: bool,
    /// host triple 白名单（小写）。
    pub host_triples: BTreeSet<String>,
    /// target triple 白名单（小写）。
    pub target_triples: BTreeSet<String>,
    /// component 白名单（小写）。
    pub components: BTreeSet<String>,
}

impl RustupVersionChainRule {
    /// 构造全量规则。
    pub fn full(version: &str) -> Self {
        Self {
            version: version.to_owned(),
            full: true,
            host_triples: BTreeSet::new(),
            target_triples: BTreeSet::new(),
            components: BTreeSet::new(),
        }
    }

    /// 判断是否命中三元组。
    pub fn includes(
        &self,
        host: Option<&str>,
        target: Option<&str>,
        component: &str,
        ignore_blank: bool,
    ) -> bool {
        if self.full {
            return true;
        }
        dimension_matches(&self.host_triples, host, ignore_blank)
            && dimension_matches(&self.target_triples, target, ignore_blank)
            && dimension_matches(&self.components, Some(component), ignore_blank)
    }

    /// 判断文件名是否命中。
    pub fn includes_file_name(&self, file_name: &str) -> bool {
        if self.full || file_name.trim().is_empty() {
            return true;
        }
        let lowered = file_name.trim().to_lowercase();
        contains_any(&self.host_triples, &lowered)
            && contains_any(&self.target_triples, &lowered)
            && contains_any(&self.components, &lowered)
    }

    /// 转换为协议选择项。
    pub fn to_selection(&self) -> RustupVersionChainSelection {
        if self.full {
            return RustupVersionChainSelection {
                version: self.version.clone(),
                scope: Some(CHAIN_SCOPE_FULL),
                ..RustupVersionChainSelection::default()
            };
        }
        RustupVersionChainSelection {
            version: self.version.clone(),
            scope: Some(CHAIN_SCOPE_SELECTED),
            host_triples: self.host_triples.iter().cloned().collect(),
            target_triples: self.target_triples.iter().cloned().collect(),
            components: self.components.iter().cloned().collect(),
        }
    }
}

pub(super) fn dimension_matches(
    allowed: &BTreeSet<String>,
    value: Option<&str>,
    ignore_blank: bool,
) -> bool {
    if allowed.is_empty() || allowed.contains(groups::MATRIX_WILDCARD) {
        return true;
    }
    // 行值 "*" 表示「该维度适用于全部取值」（rust-src、rust-mingw 在快照里
    // host/target 都是 "*"），必须放行；否则一旦指定了具体平台，这些单行
    // 制品会被三维 AND 判为不命中而漏导。
    if let Some(item) = value.map(str::trim).filter(|item| !item.is_empty()) {
        if item == groups::MATRIX_WILDCARD {
            return true;
        }
        return allowed.contains(&item.to_lowercase());
    }
    ignore_blank
}

pub(super) fn contains_any(allowed: &BTreeSet<String>, file_name: &str) -> bool {
    allowed.is_empty()
        || allowed.contains(groups::MATRIX_WILDCARD)
        || allowed.iter().any(|item| file_name.contains(item.as_str()))
}

/// 版本链选择器。
#[derive(Debug, Clone, Default)]
pub struct RustupVersionChainSelector {
    rules: BTreeMap<String, Vec<RustupVersionChainRule>>,
    order: Vec<String>,
    normalized: Vec<RustupVersionChainSelection>,
}

impl RustupVersionChainSelector {
    /// 依据协议选择项构造。
    pub fn of(selections: &[RustupVersionChainSelection]) -> Result<Self, AppError> {
        let mut selector = Self::default();
        for selection in selections {
            let version = normalize_version(&selection.version)?;
            let rule = normalize_rule(&version, selection)?;
            if !selector.order.iter().any(|item| item == &version) {
                selector.order.push(version.clone());
            }
            let bucket = selector.rules.entry(version).or_default();
            if !bucket.iter().any(|item| item == &rule) {
                bucket.push(rule.clone());
            }
            selector.normalized.push(rule.to_selection());
        }
        Ok(selector)
    }

    /// 是否存在版本选择。
    pub fn has_selections(&self) -> bool {
        !self.order.is_empty()
    }

    /// 规范化后的选择项。
    pub fn normalized_selections(&self) -> Vec<RustupVersionChainSelection> {
        self.normalized.clone()
    }

    /// 已选版本（保持插入顺序）。
    pub fn selected_versions(&self) -> Vec<String> {
        self.order.clone()
    }

    /// 判断是否包含某版本。
    pub fn contains_version(&self, version: &str) -> bool {
        let lowered = version.trim().to_lowercase();
        self.order.iter().any(|item| item == &lowered)
    }

    /// 取某版本的规则集合。
    pub fn rules_for(&self, version: &str) -> Vec<RustupVersionChainRule> {
        let lowered = version.trim().to_lowercase();
        self.rules
            .get(&lowered)
            .cloned()
            .unwrap_or_else(|| vec![RustupVersionChainRule::full(&lowered)])
    }

    /// 判断包文件是否被选中。
    pub fn includes_package(
        &self,
        version: &str,
        host: Option<&str>,
        target: Option<&str>,
        package_name: &str,
    ) -> bool {
        self.rules_for(version)
            .iter()
            .any(|rule| rule.includes(host, target, package_name, true))
    }

    /// 判断矩阵条目是否被选中。
    pub fn includes_matrix(
        &self,
        version: &str,
        host: Option<&str>,
        target: Option<&str>,
        component: &str,
    ) -> bool {
        self.rules_for(version)
            .iter()
            .any(|rule| rule.includes(host, target, component, true))
    }

    /// 判断缓存文件名是否被选中。
    pub fn includes_cache_file_name(&self, version: &str, file_name: &str) -> bool {
        self.rules_for(version)
            .iter()
            .any(|rule| rule.includes_file_name(file_name))
    }
}

pub(super) fn normalize_rule(
    version: &str,
    selection: &RustupVersionChainSelection,
) -> Result<RustupVersionChainRule, AppError> {
    let scope = selection.scope.unwrap_or(CHAIN_SCOPE_FULL);
    let hosts = normalize_values(&selection.host_triples);
    let targets = normalize_values(&selection.target_triples);
    let components = normalize_values(&selection.components);
    if scope != CHAIN_SCOPE_SELECTED
        || (hosts.is_empty() && targets.is_empty() && components.is_empty())
    {
        return Ok(RustupVersionChainRule::full(version));
    }
    Ok(RustupVersionChainRule {
        version: version.to_owned(),
        full: false,
        host_triples: hosts,
        target_triples: targets,
        components,
    })
}

pub(super) fn normalize_values(values: &[String]) -> BTreeSet<String> {
    values
        .iter()
        .map(|item| item.trim().to_lowercase())
        .filter(|item| !item.is_empty())
        .collect()
}
