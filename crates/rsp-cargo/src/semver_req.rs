//! Cargo 版本约束匹配器。
//!
//! 本模块实现 CargoSemverRequirementMatcher 与 `CargoSemverVersion`：不依赖完整 semver 语法，
//! 只支持 Cargo 仓库导入完整性分析需要的 `^`、`~`、比较符与通配写法；无法解析的约束按「无法判定」处理。

use std::cmp::Ordering;

/// 版本约束比较符。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    /// `>=`
    GreaterOrEqual,
    /// `<=`
    LessOrEqual,
    /// `>`
    Greater,
    /// `<`
    Less,
    /// `=`
    Equal,
}

impl Operator {
    fn parse(text: &str) -> Option<Self> {
        match text {
            ">=" => Some(Self::GreaterOrEqual),
            "<=" => Some(Self::LessOrEqual),
            ">" => Some(Self::Greater),
            "<" => Some(Self::Less),
            "=" => Some(Self::Equal),
            _ => None,
        }
    }

    fn matches(self, ordering: Ordering) -> bool {
        match self {
            Self::GreaterOrEqual => ordering != Ordering::Less,
            Self::LessOrEqual => ordering != Ordering::Greater,
            Self::Greater => ordering == Ordering::Greater,
            Self::Less => ordering == Ordering::Less,
            Self::Equal => ordering == Ordering::Equal,
        }
    }
}

/// 单个比较条件。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Comparator {
    operator: Operator,
    version: SemverVersion,
}

/// 可解析的版本号。
#[derive(Debug, Clone, PartialEq, Eq)]
struct SemverVersion {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: String,
}

impl SemverVersion {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let without_build = match text.split_once('+') {
            Some((head, _)) => head,
            None => text,
        };
        let (core, prerelease) = match without_build.split_once('-') {
            Some((head, tail)) => (head, tail.to_owned()),
            None => (without_build, String::new()),
        };
        let segments: Vec<&str> = core.split('.').collect();
        if segments.is_empty() || segments.len() > 3 {
            return None;
        }
        let major = parse_number(segments[0])?;
        let minor = match segments.get(1) {
            Some(value) => parse_number(value)?,
            None => 0,
        };
        let patch = match segments.get(2) {
            Some(value) => parse_number(value)?,
            None => 0,
        };
        Some(Self {
            major,
            minor,
            patch,
            prerelease,
        })
    }

    fn compare(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }

    fn caret_upper_bound(&self) -> Self {
        let (major, minor, patch) = if self.major > 0 {
            (self.major + 1, 0, 0)
        } else if self.minor > 0 {
            (0, self.minor + 1, 0)
        } else {
            (0, 0, self.patch + 1)
        };
        Self {
            major,
            minor,
            patch,
            prerelease: String::new(),
        }
    }

    fn tilde_upper_bound(&self) -> Self {
        Self {
            major: self.major,
            minor: self.minor + 1,
            patch: 0,
            prerelease: String::new(),
        }
    }
}

fn parse_number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok()
}

fn compare_prerelease(left: &str, right: &str) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            let left_parts: Vec<&str> = left.split('.').collect();
            let right_parts: Vec<&str> = right.split('.').collect();
            for (left_part, right_part) in left_parts.iter().zip(right_parts.iter()) {
                let left_num = parse_number(left_part);
                let right_num = parse_number(right_part);
                let order = match (left_num, right_num) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    // 数字段小于非数字段，其余按 ASCII 字典序（对齐 semver crate 的 Prerelease Ord）。
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => left_part.cmp(right_part),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
            // 前缀相同时，段数更多的预发布版本更大。
            left_parts.len().cmp(&right_parts.len())
        }
    }
}

/// 版本约束，空列表表示无条件满足。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Requirement {
    comparators: Vec<Comparator>,
}

impl Requirement {
    fn matches(&self, version: &SemverVersion) -> bool {
        self.comparators.iter().all(|comparator| {
            comparator
                .operator
                .matches(version.compare(&comparator.version))
        })
    }

    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() || text == "*" {
            return Some(Self {
                comparators: Vec::new(),
            });
        }
        let mut comparators = Vec::new();
        for segment in text.split(',') {
            let segment = segment.trim();
            if segment.is_empty() {
                continue;
            }
            comparators.extend(parse_segment(segment)?);
        }
        Some(Self { comparators })
    }
}

fn parse_segment(segment: &str) -> Option<Vec<Comparator>> {
    if let Some(rest) = segment.strip_prefix('^') {
        return parse_caret(rest.trim());
    }
    if let Some(rest) = segment.strip_prefix('~') {
        return parse_tilde(rest.trim());
    }
    for prefix in [">=", "<=", ">", "<", "="] {
        if let Some(rest) = segment.strip_prefix(prefix) {
            return parse_comparator(prefix, rest.trim());
        }
    }
    if is_wildcard(segment) {
        parse_wildcard(segment)
    } else {
        parse_caret(segment)
    }
}

fn is_wildcard(text: &str) -> bool {
    let lowered = text.to_ascii_lowercase();
    lowered.contains('*') || lowered.contains('x')
}

fn parse_caret(text: &str) -> Option<Vec<Comparator>> {
    let version = SemverVersion::parse(text)?;
    let upper = version.caret_upper_bound();
    Some(vec![
        Comparator {
            operator: Operator::GreaterOrEqual,
            version: version.clone(),
        },
        Comparator {
            operator: Operator::Less,
            version: upper,
        },
    ])
}

fn parse_tilde(text: &str) -> Option<Vec<Comparator>> {
    let version = SemverVersion::parse(text)?;
    let upper = version.tilde_upper_bound();
    Some(vec![
        Comparator {
            operator: Operator::GreaterOrEqual,
            version: version.clone(),
        },
        Comparator {
            operator: Operator::Less,
            version: upper,
        },
    ])
}

fn parse_comparator(operator: &str, text: &str) -> Option<Vec<Comparator>> {
    if is_wildcard(text) {
        return parse_wildcard(text);
    }
    let operator = Operator::parse(operator)?;
    let version = SemverVersion::parse(text)?;
    Some(vec![Comparator { operator, version }])
}

fn parse_wildcard(text: &str) -> Option<Vec<Comparator>> {
    let lowered = text.to_ascii_lowercase();
    let normalized = lowered.replace('x', "*");
    if normalized.trim() == "*" {
        return Some(Vec::new());
    }
    let segments: Vec<&str> = normalized.split('.').collect();
    if segments.is_empty() || segments.len() > 3 {
        return None;
    }
    let is_wild = |value: &str| value == "*";
    let Some(major) = parse_number(segments[0]) else {
        return if is_wild(segments[0]) {
            Some(Vec::new())
        } else {
            None
        };
    };
    match segments.len() {
        1 => Some(vec![
            Comparator {
                operator: Operator::GreaterOrEqual,
                version: SemverVersion {
                    major,
                    minor: 0,
                    patch: 0,
                    prerelease: String::new(),
                },
            },
            Comparator {
                operator: Operator::Less,
                version: SemverVersion {
                    major: major + 1,
                    minor: 0,
                    patch: 0,
                    prerelease: String::new(),
                },
            },
        ]),
        2 => {
            if is_wild(segments[1]) {
                return Some(vec![
                    Comparator {
                        operator: Operator::GreaterOrEqual,
                        version: SemverVersion {
                            major,
                            minor: 0,
                            patch: 0,
                            prerelease: String::new(),
                        },
                    },
                    Comparator {
                        operator: Operator::Less,
                        version: SemverVersion {
                            major: major + 1,
                            minor: 0,
                            patch: 0,
                            prerelease: String::new(),
                        },
                    },
                ]);
            }
            let minor = parse_number(segments[1])?;
            Some(vec![
                Comparator {
                    operator: Operator::GreaterOrEqual,
                    version: SemverVersion {
                        major,
                        minor,
                        patch: 0,
                        prerelease: String::new(),
                    },
                },
                Comparator {
                    operator: Operator::Less,
                    version: SemverVersion {
                        major,
                        minor: minor + 1,
                        patch: 0,
                        prerelease: String::new(),
                    },
                },
            ])
        }
        _ => {
            let minor = parse_number(segments[1])?;
            if is_wild(segments[2]) {
                return Some(vec![
                    Comparator {
                        operator: Operator::GreaterOrEqual,
                        version: SemverVersion {
                            major,
                            minor,
                            patch: 0,
                            prerelease: String::new(),
                        },
                    },
                    Comparator {
                        operator: Operator::Less,
                        version: SemverVersion {
                            major,
                            minor: minor + 1,
                            patch: 0,
                            prerelease: String::new(),
                        },
                    },
                ]);
            }
            let patch = parse_number(segments[2])?;
            Some(vec![Comparator {
                operator: Operator::Equal,
                version: SemverVersion {
                    major,
                    minor,
                    patch,
                    prerelease: String::new(),
                },
            }])
        }
    }
}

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
    let requirement = Requirement::parse(requirement)?;
    Some(candidates.iter().any(|candidate| {
        SemverVersion::parse(candidate).is_some_and(|version| requirement.matches(&version))
    }))
}

/// 约束是否可解析。
pub fn is_parseable(requirement: &str) -> bool {
    Requirement::parse(requirement).is_some()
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
        let alpha = SemverVersion::parse("1.0.0-alpha").expect("可解析");
        let release = SemverVersion::parse("1.0.0").expect("可解析");
        assert_eq!(alpha.compare(&release), Ordering::Less);
    }

    #[test]
    fn prerelease_numeric_segments_sort_numerically() {
        let alpha2 = SemverVersion::parse("1.0.0-alpha.2").expect("可解析");
        let alpha10 = SemverVersion::parse("1.0.0-alpha.10").expect("可解析");
        assert_eq!(alpha2.compare(&alpha10), Ordering::Less);
        let numeric = SemverVersion::parse("1.0.0-1").expect("可解析");
        let alpha = SemverVersion::parse("1.0.0-alpha").expect("可解析");
        assert_eq!(numeric.compare(&alpha), Ordering::Less);
        let short = SemverVersion::parse("1.0.0-alpha").expect("可解析");
        let long = SemverVersion::parse("1.0.0-alpha.1").expect("可解析");
        assert_eq!(short.compare(&long), Ordering::Less);
    }

    #[test]
    fn invalid_requirement_is_not_parseable() {
        assert!(!is_parseable("not-a-version"));
        assert!(!any_matches("not-a-version", &candidates(&["1.0.0"])));
    }
}
