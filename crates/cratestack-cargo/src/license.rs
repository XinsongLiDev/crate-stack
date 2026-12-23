//! 发布时的 SPDX 许可证策略过滤。
//!
//! 使用 `spdx` 库解析发布包内 `Cargo.toml` 的 `package.license` 表达式并校验
//! 标识符，未知或非法表达式由 `license_unknown_policy` 决定放行还是拒绝。
//!
//! 判定语义与 SPDX 表达式一致：`OR` 只需一支被允许，`AND` 必须每支都被允许，
//! `WITH` 为许可证加上例外；允许清单里不带例外的条目对任意例外都放行（例外只增加权限）。

use std::collections::BTreeSet;

use cratestack_config::{CargoGovernanceConfig, LicenseUnknownPolicy};
use spdx::{Expression, LicenseItem, LicenseReq, Licensee, ParseMode};

use crate::index::CargoIndexPath;

/// 许可证判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LicenseVerdict {
    /// 允许发布。
    Allow,
    /// 拒绝发布，附中文原因。
    Deny(String),
}

impl LicenseVerdict {
    /// 是否允许。
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allow)
    }

    /// 拒绝原因；允许时返回 `None`。
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Allow => None,
            Self::Deny(reason) => Some(reason.as_str()),
        }
    }
}

/// 允许清单中的一条：SPDX 许可证与可选例外。
#[derive(Debug, Clone)]
struct AllowedLicense {
    req: LicenseReq,
}

impl AllowedLicense {
    fn parse(raw: &str) -> Option<Self> {
        let expression = Expression::parse_mode(raw.trim(), ParseMode::LAX).ok()?;
        let mut requirements = expression.requirements();
        let req = requirements.next()?.req.clone();
        if requirements.next().is_some() {
            tracing::warn!(license = %raw, "允许清单只支持单个许可证，复合表达式已忽略");
            return None;
        }
        let req = match req.license {
            LicenseItem::Spdx { id, or_later } => {
                if or_later {
                    tracing::warn!(license = %raw, "允许清单不支持 or-later 后缀，已按基础标识符处理");
                }
                LicenseReq {
                    license: LicenseItem::Spdx {
                        id,
                        or_later: false,
                    },
                    addition: req.addition,
                }
            }
            LicenseItem::Other(_) => req,
        };
        Some(Self { req })
    }

    fn satisfies(&self, req: &LicenseReq) -> bool {
        // 允许清单不带例外时，需求侧任意例外都视为放行。
        let candidate = LicenseReq {
            license: req.license.clone(),
            addition: if self.req.addition.is_none() {
                None
            } else {
                req.addition.clone()
            },
        };
        Licensee::new(self.req.license.clone(), self.req.addition.clone()).satisfies(&candidate)
    }
}

/// 许可证过滤策略。
#[derive(Debug, Clone, Default)]
pub struct LicenseFilter {
    enabled: bool,
    allowed: Vec<AllowedLicense>,
    unknown: LicenseUnknownPolicy,
    exempt: BTreeSet<String>,
}

impl LicenseFilter {
    /// 从配置构造过滤策略；非法允许条目会被忽略并记 `warn`。
    pub fn from_config(config: &CargoGovernanceConfig) -> Self {
        let allowed = config
            .license_allowed
            .iter()
            .filter_map(|license| AllowedLicense::parse(license))
            .collect();
        let exempt = config
            .license_exempt_crates
            .iter()
            .map(|name| CargoIndexPath::normalize_crate_name(name.trim()))
            .filter(|name| !name.is_empty())
            .collect();
        Self {
            enabled: config.license_filter_enabled,
            allowed,
            unknown: config.license_unknown_policy,
            exempt,
        }
    }

    /// 是否启用过滤。
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 判定一次发布是否通过许可证过滤。
    ///
    /// `license` 为 `Cargo.toml` 的 `package.license`；缺失或为空按未知处理。
    pub fn check(&self, crate_name: &str, license: Option<&str>) -> LicenseVerdict {
        if !self.enabled {
            return LicenseVerdict::Allow;
        }
        if self
            .exempt
            .contains(&CargoIndexPath::normalize_crate_name(crate_name))
        {
            return LicenseVerdict::Allow;
        }
        let Some(license) = license.map(str::trim).filter(|value| !value.is_empty()) else {
            return self.unknown("crate 未声明 license".to_owned());
        };
        let Ok(expression) = Expression::parse_mode(license, ParseMode::LAX) else {
            return self.unknown(format!("license \"{license}\" 不是合法的 SPDX 表达式"));
        };
        if expression.evaluate(|req| self.allowed.iter().any(|entry| entry.satisfies(req))) {
            LicenseVerdict::Allow
        } else {
            LicenseVerdict::Deny(format!("license \"{license}\" 不在允许清单内"))
        }
    }

    fn unknown(&self, reason: String) -> LicenseVerdict {
        match self.unknown {
            LicenseUnknownPolicy::Allow => LicenseVerdict::Allow,
            LicenseUnknownPolicy::Deny => LicenseVerdict::Deny(reason),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(
        enabled: bool,
        allowed: &[&str],
        unknown: LicenseUnknownPolicy,
        exempt: &[&str],
    ) -> CargoGovernanceConfig {
        CargoGovernanceConfig {
            license_filter_enabled: enabled,
            license_allowed: allowed.iter().map(|item| (*item).to_owned()).collect(),
            license_unknown_policy: unknown,
            license_exempt_crates: exempt.iter().map(|item| (*item).to_owned()).collect(),
            ..CargoGovernanceConfig::default()
        }
    }

    fn check(allowed: &[&str], unknown: LicenseUnknownPolicy, license: Option<&str>) -> bool {
        let filter = LicenseFilter::from_config(&config(true, allowed, unknown, &[]));
        filter.check("demo", license).is_allowed()
    }

    #[test]
    fn disabled_filter_allows_everything() {
        let filter =
            LicenseFilter::from_config(&config(false, &[], LicenseUnknownPolicy::Deny, &[]));
        assert!(filter.check("demo", Some("GPL-3.0-only")).is_allowed());
        assert!(filter.check("demo", None).is_allowed());
    }

    #[test]
    fn single_license_is_checked() {
        assert!(check(&["MIT"], LicenseUnknownPolicy::Deny, Some("MIT")));
        assert!(check(&["MIT"], LicenseUnknownPolicy::Deny, Some("mit")));
        assert!(!check(
            &["MIT"],
            LicenseUnknownPolicy::Deny,
            Some("GPL-3.0-only")
        ));
    }

    #[test]
    fn or_expression_needs_one_allowed_branch() {
        assert!(check(
            &["Apache-2.0"],
            LicenseUnknownPolicy::Deny,
            Some("MIT OR Apache-2.0")
        ));
        assert!(!check(
            &["Apache-2.0"],
            LicenseUnknownPolicy::Deny,
            Some("MIT OR GPL-3.0-only")
        ));
    }

    #[test]
    fn and_expression_needs_every_branch_allowed() {
        assert!(check(
            &["MIT", "Unicode-3.0"],
            LicenseUnknownPolicy::Deny,
            Some("MIT AND Unicode-3.0")
        ));
        assert!(!check(
            &["MIT", "Unicode-3.0"],
            LicenseUnknownPolicy::Deny,
            Some("MIT AND BSD-3-Clause")
        ));
        assert!(check(
            &["Apache-2.0", "Unicode-3.0"],
            LicenseUnknownPolicy::Deny,
            Some("(MIT OR Apache-2.0) AND Unicode-3.0")
        ));
    }

    #[test]
    fn and_binds_tighter_than_or() {
        // MIT OR (Apache-2.0 AND Unicode-3.0)：只剩 MIT 一支可用时整体仍成立。
        assert!(check(
            &["MIT"],
            LicenseUnknownPolicy::Deny,
            Some("MIT OR Apache-2.0 AND Unicode-3.0")
        ));
        // (MIT AND Apache-2.0) OR Unicode-3.0：只有 MIT 时整体不成立。
        assert!(!check(
            &["MIT"],
            LicenseUnknownPolicy::Deny,
            Some("MIT AND Apache-2.0 OR Unicode-3.0")
        ));
    }

    #[test]
    fn exception_only_narrows_when_allow_list_has_one() {
        assert!(check(
            &["Apache-2.0"],
            LicenseUnknownPolicy::Deny,
            Some("Apache-2.0 WITH LLVM-exception")
        ));
        assert!(!check(
            &["Apache-2.0 WITH Classpath-exception-2.0"],
            LicenseUnknownPolicy::Deny,
            Some("Apache-2.0 WITH LLVM-exception")
        ));
        assert!(check(
            &["Apache-2.0 WITH Classpath-exception-2.0"],
            LicenseUnknownPolicy::Deny,
            Some("Apache-2.0 WITH Classpath-exception-2.0")
        ));
    }

    #[test]
    fn missing_license_follows_unknown_policy() {
        assert!(check(&["MIT"], LicenseUnknownPolicy::Allow, None));
        assert!(!check(&["MIT"], LicenseUnknownPolicy::Deny, None));
        assert!(!check(&["MIT"], LicenseUnknownPolicy::Deny, Some("  ")));
    }

    #[test]
    fn invalid_expression_follows_unknown_policy() {
        assert!(!check(
            &["MIT"],
            LicenseUnknownPolicy::Deny,
            Some("MIT AND")
        ));
        assert!(!check(
            &["MIT"],
            LicenseUnknownPolicy::Deny,
            Some("MIT $ GPL")
        ));
        assert!(check(
            &["MIT"],
            LicenseUnknownPolicy::Allow,
            Some("MIT AND")
        ));
    }

    #[test]
    fn exempt_crate_is_always_allowed() {
        let filter = LicenseFilter::from_config(&config(
            true,
            &["MIT"],
            LicenseUnknownPolicy::Deny,
            &["DeMo"],
        ));
        assert!(filter.check("demo", Some("GPL-3.0-only")).is_allowed());
    }

    #[test]
    fn deny_reason_mentions_license() {
        let filter =
            LicenseFilter::from_config(&config(true, &["MIT"], LicenseUnknownPolicy::Deny, &[]));
        let verdict = filter.check("demo", Some("GPL-3.0-only"));
        let reason = verdict.reason().unwrap_or_default();
        assert!(reason.contains("GPL-3.0-only"), "{reason}");
    }

    #[test]
    fn or_later_suffix_matches_declared_license() {
        assert!(check(
            &["GPL-3.0-or-later"],
            LicenseUnknownPolicy::Deny,
            Some("GPL-3.0+")
        ));
        assert!(!check(
            &["GPL-3.0"],
            LicenseUnknownPolicy::Deny,
            Some("GPL-3.0+")
        ));
        assert!(check(
            &["GPL-3.0"],
            LicenseUnknownPolicy::Deny,
            Some("GPL-3.0")
        ));
    }

    #[test]
    fn unknown_identifier_follows_unknown_policy() {
        assert!(!check(
            &["MIT"],
            LicenseUnknownPolicy::Deny,
            Some("Not-a-real-license")
        ));
        assert!(check(
            &["MIT"],
            LicenseUnknownPolicy::Allow,
            Some("Not-a-real-license")
        ));
    }
}
