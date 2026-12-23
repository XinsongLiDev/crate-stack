//! Cargo 索引治理策略。
//!
//! 目前实现发布年龄过滤（ReleaseAgeFilter）：上游代理索引中的行如果发布时间
//! 距当前不足最小年龄，则不进入合并后的 sparse index，避免刚上游发布的新版本
//! 被立即引入。本地发布（`crate_version` 表）的 `published_at` 只用于生成索引行的
//! `pubtime`，发布动作本身即人工授权，因此不参与过滤。

use std::collections::BTreeSet;

use chrono::{DateTime, TimeDelta, Utc};
use cratestack_config::CargoGovernanceConfig;

use crate::index::CargoIndexPath;

/// 发布年龄过滤策略。
///
/// 由 `[cargo.governance]` 配置构造；未启用时所有行原样放行。
#[derive(Debug, Clone, Default)]
pub struct ReleaseAgeFilter {
    enabled: bool,
    min_age: TimeDelta,
    exempt: BTreeSet<String>,
}

impl ReleaseAgeFilter {
    /// 从配置构造过滤策略。
    ///
    /// 最小年龄按分钟配置，超过 `i64` 可表示范围时取上界；豁免 crate 名统一
    /// 归一化为小写，保证与索引行的 crate 名比较一致。
    pub fn from_config(config: &CargoGovernanceConfig) -> Self {
        let minutes = i64::try_from(config.release_age_min_minutes).unwrap_or(i64::MAX);
        let min_age = TimeDelta::try_minutes(minutes).unwrap_or(TimeDelta::zero());
        let exempt = config
            .release_age_exempt_crates
            .iter()
            .map(|name| CargoIndexPath::normalize_crate_name(name.trim()))
            .filter(|name| !name.is_empty())
            .collect();
        Self {
            enabled: config.release_age_enabled,
            min_age,
            exempt,
        }
    }

    /// 是否启用过滤。
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 最小发布年龄。
    pub fn min_age(&self) -> TimeDelta {
        self.min_age
    }

    /// 判断一条上游索引行是否需要被过滤掉。
    ///
    /// `pubtime` 缺失或无法解析时视为足够旧（crates.io 历史条目已回填发布时间，
    /// 缺失通常意味着上游自定义索引），放行以避免误伤。
    pub fn should_filter(&self, name: &str, pubtime: Option<&str>, now: DateTime<Utc>) -> bool {
        if !self.enabled {
            return false;
        }
        let normalized = CargoIndexPath::normalize_crate_name(name);
        if self.exempt.contains(&normalized) {
            return false;
        }
        let Some(pubtime) = pubtime else {
            return false;
        };
        let Ok(published_at) = DateTime::parse_from_rfc3339(pubtime.trim()) else {
            tracing::warn!(crate_name = %name, pubtime = %pubtime, "上游索引的 pubtime 无法解析，按足够旧处理");
            return false;
        };
        let published_at = published_at.with_timezone(&Utc);
        published_at + self.min_age > now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .expect("时间应可解析")
            .with_timezone(&Utc)
    }

    fn config(enabled: bool, minutes: u64, exempt: &[&str]) -> CargoGovernanceConfig {
        CargoGovernanceConfig {
            release_age_enabled: enabled,
            release_age_min_minutes: minutes,
            release_age_exempt_crates: exempt.iter().map(|name| (*name).to_owned()).collect(),
            ..CargoGovernanceConfig::default()
        }
    }

    #[test]
    fn disabled_filter_keeps_everything() {
        let filter = ReleaseAgeFilter::from_config(&config(false, 1440, &[]));
        assert!(!filter.should_filter("demo", Some("2026-01-01T00:00:00Z"), now()));
    }

    #[test]
    fn fresh_release_is_filtered() {
        let filter = ReleaseAgeFilter::from_config(&config(true, 1440, &[]));
        assert!(filter.should_filter("demo", Some("2025-12-31T23:00:00Z"), now()));
    }

    #[test]
    fn old_release_is_kept() {
        let filter = ReleaseAgeFilter::from_config(&config(true, 1440, &[]));
        assert!(!filter.should_filter("demo", Some("2025-12-30T00:00:00Z"), now()));
    }

    #[test]
    fn missing_pubtime_is_kept() {
        let filter = ReleaseAgeFilter::from_config(&config(true, 1440, &[]));
        assert!(!filter.should_filter("demo", None, now()));
    }

    #[test]
    fn exempt_crate_is_kept_regardless_of_case() {
        let filter = ReleaseAgeFilter::from_config(&config(true, 1440, &["DeMo"]));
        assert!(!filter.should_filter("demo", Some("2025-12-31T23:00:00Z"), now()));
    }

    #[test]
    fn unparsable_pubtime_is_kept() {
        let filter = ReleaseAgeFilter::from_config(&config(true, 1440, &[]));
        assert!(!filter.should_filter("demo", Some("not-a-time"), now()));
    }
}
