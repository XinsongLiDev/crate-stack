//! 发布时的 SPDX 许可证策略过滤。
//!
//! 只解析发布包内 `Cargo.toml` 的 `package.license` 表达式，按配置的允许清单判定，
//! 不引入 SPDX 许可证清单依赖：表达式里的许可证标识符按字面比较（ASCII 不区分大小写），
//! 未知标识符由 `license_unknown_policy` 决定放行还是拒绝。
//!
//! 判定语义与 SPDX 表达式一致：`OR` 只需一支被允许，`AND` 必须每支都被允许，
//! `WITH` 为许可证加上例外；允许清单里不带例外的条目对任意例外都放行（例外只增加权限）。

use std::collections::BTreeSet;

use rsp_config::{CargoGovernanceConfig, LicenseUnknownPolicy};

use crate::index::CargoIndexPath;

/// 许可证判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// 允许清单中的一条：许可证标识符与可选例外。
#[derive(Debug, Clone, PartialEq, Eq)]
struct AllowedLicense {
    id: String,
    exception: Option<String>,
}

impl AllowedLicense {
    fn parse(raw: &str) -> Option<Self> {
        let expr = Expression::parse(raw.trim())?;
        match expr {
            Expression::License {
                id,
                or_later,
                exception,
            } => {
                if or_later {
                    tracing::warn!(license = %raw, "允许清单不支持 or-later 后缀，已按基础标识符处理");
                }
                Some(Self { id, exception })
            }
            Expression::And(_, _) | Expression::Or(_, _) => {
                tracing::warn!(license = %raw, "允许清单只支持单个许可证，复合表达式已忽略");
                None
            }
        }
    }

    fn satisfies(&self, id: &str, exception: Option<&str>) -> bool {
        if !eq_ignore_ascii_case(&self.id, id) {
            return false;
        }
        match (&self.exception, exception) {
            // 允许清单不带例外时，需求侧任意例外都视为放行。
            (None, _) => true,
            (Some(allowed), Some(required)) => eq_ignore_ascii_case(allowed, required),
            (Some(_), None) => false,
        }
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
        let Some(expression) = Expression::parse(license) else {
            return self.unknown(format!("license \"{license}\" 不是合法的 SPDX 表达式"));
        };
        if expression.evaluate(&self.allowed) {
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

/// 解析后的 SPDX 表达式。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Expression {
    License {
        id: String,
        or_later: bool,
        exception: Option<String>,
    },
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
}

impl Expression {
    /// 解析表达式；失败返回 `None`。
    fn parse(input: &str) -> Option<Self> {
        let tokens = tokenize(input)?;
        if tokens.is_empty() {
            return None;
        }
        let mut parser = Parser {
            tokens,
            position: 0,
        };
        let expression = parser.parse_or()?;
        if parser.position != parser.tokens.len() {
            return None;
        }
        Some(expression)
    }

    fn evaluate(&self, allowed: &[AllowedLicense]) -> bool {
        match self {
            Self::License {
                id,
                or_later: _,
                exception,
            } => allowed
                .iter()
                .any(|entry| entry.satisfies(id, exception.as_deref())),
            Self::And(left, right) => left.evaluate(allowed) && right.evaluate(allowed),
            Self::Or(left, right) => left.evaluate(allowed) || right.evaluate(allowed),
        }
    }
}

/// 词法单元。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    And,
    Or,
    With,
    Word(String),
}

fn tokenize(input: &str) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, tokens: &mut Vec<Token>| {
        if current.is_empty() {
            return;
        }
        let token = match current.to_ascii_lowercase().as_str() {
            "and" => Token::And,
            "or" => Token::Or,
            "with" => Token::With,
            _ => Token::Word(current.clone()),
        };
        tokens.push(token);
        current.clear();
    };
    for ch in input.chars() {
        match ch {
            '(' => {
                flush(&mut current, &mut tokens);
                tokens.push(Token::Open);
            }
            ')' => {
                flush(&mut current, &mut tokens);
                tokens.push(Token::Close);
            }
            c if c.is_whitespace() => flush(&mut current, &mut tokens),
            c if c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '+' | ':') => {
                current.push(c);
            }
            _ => return None,
        }
    }
    flush(&mut current, &mut tokens);
    Some(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn parse_or(&mut self) -> Option<Expression> {
        let mut expression = self.parse_and()?;
        while self.peek() == Some(&Token::Or) {
            self.position += 1;
            let right = self.parse_and()?;
            expression = Expression::Or(Box::new(expression), Box::new(right));
        }
        Some(expression)
    }

    fn parse_and(&mut self) -> Option<Expression> {
        let mut expression = self.parse_factor()?;
        while self.peek() == Some(&Token::And) {
            self.position += 1;
            let right = self.parse_factor()?;
            expression = Expression::And(Box::new(expression), Box::new(right));
        }
        Some(expression)
    }

    fn parse_factor(&mut self) -> Option<Expression> {
        match self.next()? {
            Token::Open => {
                let expression = self.parse_or()?;
                match self.next()? {
                    Token::Close => Some(expression),
                    _ => None,
                }
            }
            Token::Word(word) => {
                let (id, or_later) = split_or_later(&word);
                let exception = if self.peek() == Some(&Token::With) {
                    self.position += 1;
                    match self.next()? {
                        Token::Word(exception) => Some(exception),
                        _ => return None,
                    }
                } else {
                    None
                };
                Some(Expression::License {
                    id,
                    or_later,
                    exception,
                })
            }
            _ => None,
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned()?;
        self.position += 1;
        Some(token)
    }
}

fn split_or_later(word: &str) -> (String, bool) {
    match word.strip_suffix('+') {
        Some(base) if !base.is_empty() => (base.to_owned(), true),
        _ => (word.to_owned(), false),
    }
}

fn eq_ignore_ascii_case(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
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
    fn or_later_suffix_is_treated_as_base_license() {
        assert!(check(
            &["GPL-3.0"],
            LicenseUnknownPolicy::Deny,
            Some("GPL-3.0+")
        ));
    }
}
