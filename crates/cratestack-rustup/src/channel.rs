//! rustup 通道与版本目录基础类型。

use serde::{Deserialize, Serialize};

/// rustup 通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Channel {
    Stable,
    Beta,
    Nightly,
}

impl Channel {
    /// 解析通道字符串，未知值返回 `None`。
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "stable" => Some(Self::Stable),
            "beta" => Some(Self::Beta),
            "nightly" => Some(Self::Nightly),
            _ => None,
        }
    }

    /// 通道名称。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
            Self::Nightly => "nightly",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_is_case_insensitive() {
        assert_eq!(Channel::parse("STABLE"), Some(Channel::Stable));
    }

    #[test]
    fn unknown_channel_is_none() {
        assert_eq!(Channel::parse("custom"), None);
    }
}
