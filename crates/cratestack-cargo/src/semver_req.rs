//! Cargo 版本约束匹配器。
//!
//! 约束解析与版本比较全部委托给 `semver` crate（Cargo 自身使用的实现），本模块只保留
//! Cargo 仓库导入完整性分析需要的三态语义：`Some(true)` 命中、`Some(false)` 全部不命中、
//! `None` 约束不可解析。无法解析的约束按「无法判定」处理，不能误判成缺失。

use semver::{Version, VersionReq};

/// 判断候选版本中是否存在满足约束的版本。
///
/// 约束无法解析时返回 `false`，调用方据此把依赖归入「无法判定」。
pub fn any_matches(requirement: &str, candidates: &[String]) -> bool {
    matches_requirement(requirement, candidates).unwrap_or(false)
}

/// 三态判定：`None` 表示约束无法解析，`Some(true)` 表示存在匹配版本，`Some(false)` 表示全部不匹配。
///
/// 导入完整性分析需要区分「无法判定」与「确实缺失」，因此单独暴露三态接口。
pub fn matches_requirement(requirement: &str, candidates: &[String]) -> Option<bool> {
    let requirement = VersionReq::parse(requirement).ok()?;
    Some(candidates.iter().any(|candidate| {
        Version::parse(candidate).is_ok_and(|version| requirement.matches(&version))
    }))
}

/// 约束是否可解析。
pub fn is_parseable(requirement: &str) -> bool {
    VersionReq::parse(requirement).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn caret_matches_compatible_versions() {
        let list = candidates(&["1.2.3", "1.9.0", "2.0.0"]);
        assert!(any_matches("^1.2", &list));
        assert!(!any_matches("^1.2.4", &candidates(&["1.2.3", "2.0.0"])));
        assert!(any_matches("^0.2", &candidates(&["0.2.9", "0.3.0"])));
        assert!(!any_matches("^0.2", &candidates(&["0.3.0"])));
    }

    #[test]
    fn tilde_matches_patch_range() {
        assert!(any_matches("~1.2", &candidates(&["1.2.9"])));
        assert!(!any_matches("~1.2", &candidates(&["1.3.0"])));
    }

    #[test]
    fn bare_version_is_caret() {
        assert!(any_matches("1.2", &candidates(&["1.5.0"])));
        assert!(!any_matches("1.2", &candidates(&["2.0.0"])));
    }

    #[test]
    fn comparators_combine_with_and() {
        let list = candidates(&["1.0.0", "1.5.0", "2.0.0"]);
        assert!(any_matches(">=1.0, <2.0", &list));
        assert!(!any_matches(">=1.6, <2.0", &list));
    }

    #[test]
    fn wildcards_are_supported() {
        assert!(any_matches("*", &candidates(&["0.0.1"])));
        assert!(any_matches("1.*", &candidates(&["1.9.9"])));
        assert!(!any_matches("1.*", &candidates(&["2.0.0"])));
        assert!(any_matches("1.2.x", &candidates(&["1.2.7"])));
        assert!(!any_matches("1.2.x", &candidates(&["1.3.0"])));
    }

    #[test]
    fn prerelease_sorts_below_release() {
        let alpha = Version::parse("1.0.0-alpha").expect("可解析");
        let release = Version::parse("1.0.0").expect("可解析");
        assert!(alpha < release);
    }

    #[test]
    fn prerelease_numeric_segments_sort_numerically() {
        let alpha2 = Version::parse("1.0.0-alpha.2").expect("可解析");
        let alpha10 = Version::parse("1.0.0-alpha.10").expect("可解析");
        assert!(alpha2 < alpha10);
        let numeric = Version::parse("1.0.0-1").expect("可解析");
        let alpha = Version::parse("1.0.0-alpha").expect("可解析");
        assert!(numeric < alpha);
        let short = Version::parse("1.0.0-alpha").expect("可解析");
        let long = Version::parse("1.0.0-alpha.1").expect("可解析");
        assert!(short < long);
    }

    #[test]
    fn invalid_requirement_is_not_parseable() {
        assert!(!is_parseable("not-a-version"));
        assert!(!any_matches("not-a-version", &candidates(&["1.0.0"])));
    }
}
