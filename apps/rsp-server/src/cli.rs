//! 启动参数解析（clap derive）。
//!
//! 只实现启动所需的少量参数，优先级高于配置文件与 `RSP_` 环境变量。
//! 配置文件可用 `-c` / `--conf` / `--config` 指定，只需写要改的字段，
//! 其余取默认值。语义见 `docs/protocols/config.md` 与 `docs/decisions/0005-cli-overrides.md`。

use std::io::Write;
use std::path::PathBuf;

use clap::Parser;
use rsp_config::{ConfigOverrides, DeploymentMode};

/// 命令行入口。
///
/// 帮助、版本与取值校验统一由 clap 生成：`--help` / `--version` 输出到标准输出并以 0 退出，
/// 未知参数、缺少取值与非法取值输出到标准错误并以 2 退出。
#[derive(Debug, Parser)]
#[command(
    name = "rsp-server",
    version,
    disable_help_flag = true,
    disable_version_flag = true,
    about = "RSP Manager 服务端",
    long_about = "RSP Manager 服务端。配置来源优先级：命令行 > RSP_ 环境变量 > 配置文件 > 内置默认值。",
    next_help_heading = "选项",
    help_template = "{about-with-newline}\n用法: {usage}\n\n{all-args}{after-help}",
    after_help = "示例:\n  rsp-server --config /etc/rsp/config.toml\n  rsp-server --port 18080 --host 127.0.0.1\n  rsp-server --print-config"
)]
pub struct Cli {
    /// 指定配置文件路径；优先于 RSP_CONFIG 与默认的 config/default.toml，路径必须存在
    ///
    /// 文件只需写要改的字段，其余取内置默认值，再叠加 `RSP_` 环境变量。
    #[arg(
        short = 'c',
        long = "config",
        visible_alias = "conf",
        value_name = "路径"
    )]
    config: Option<PathBuf>,

    /// 覆盖 server.host，例如 127.0.0.1
    #[arg(long, value_name = "地址")]
    host: Option<String>,

    /// 覆盖 server.port，取值 1-65535
    #[arg(long, value_name = "端口", value_parser = clap::value_parser!(u16).range(1..))]
    port: Option<u16>,

    /// 覆盖 deployment.mode，取值 auto / intranet / internet / mixed
    #[arg(long, value_name = "模式", value_parser = parse_mode)]
    mode: Option<DeploymentMode>,

    /// 打印生效配置（口令脱敏）后退出
    #[arg(long)]
    print_config: bool,

    /// 打印本说明后退出
    #[arg(short = 'h', long = "help", action = clap::ArgAction::Help)]
    help: Option<bool>,

    /// 打印版本号后退出
    #[arg(short = 'V', long = "version", action = clap::ArgAction::Version)]
    version: Option<bool>,
}

/// 启动选项。
#[derive(Debug)]
pub struct StartOptions {
    /// 命令行对配置的覆盖项。
    pub overrides: ConfigOverrides,
    /// 是否只打印生效配置。
    pub print_config: bool,
}

/// 解析进程参数并转换为启动选项；解析失败时直接按 clap 的约定退出
/// （`--help` / `--version` 输出到标准输出并以 0 退出，其余错误以 2 退出）。
pub fn parse_start_options() -> StartOptions {
    Cli::parse().into_start_options()
}

impl Cli {
    /// 转换为启动选项。
    pub fn into_start_options(self) -> StartOptions {
        let mut overrides = ConfigOverrides::default();
        if let Some(path) = self.config {
            overrides = overrides.with_config_path(path);
        }
        if let Some(host) = self.host {
            overrides = overrides.with_host(host);
        }
        if let Some(port) = self.port {
            overrides = overrides.with_port(port);
        }
        if let Some(mode) = self.mode {
            overrides = overrides.with_mode(mode);
        }
        StartOptions {
            overrides,
            print_config: self.print_config,
        }
    }
}

fn parse_mode(value: &str) -> Result<DeploymentMode, String> {
    DeploymentMode::parse(value)
        .ok_or_else(|| format!("只接受 auto / intranet / internet / mixed，收到 {value}"))
}

/// 向标准输出写一段文本。
pub fn print(text: &str) -> std::io::Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}

/// 向标准错误写一段文本；写入失败时忽略，避免启动期错误被二次错误掩盖。
pub fn report(text: &str) {
    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(text.as_bytes());
    let _ = stderr.write_all(b"\n");
    let _ = stderr.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    fn argv(raw: &[&str]) -> Vec<String> {
        let mut argv = vec!["rsp-server".to_owned()];
        argv.extend(raw.iter().map(|value| (*value).to_owned()));
        argv
    }

    fn run(raw: &[&str]) -> StartOptions {
        Cli::try_parse_from(argv(raw))
            .expect("参数应可解析")
            .into_start_options()
    }

    fn parse_error(raw: &[&str]) -> clap::Error {
        Cli::try_parse_from(argv(raw)).expect_err("参数应被拒绝")
    }

    #[test]
    fn no_arguments_runs_without_overrides() {
        let options = run(&[]);
        assert!(!options.print_config);
        assert!(options.overrides.config_path().is_none());
        let mut config = rsp_config::Config::default();
        options.overrides.apply(&mut config);
        assert_eq!(config.server.port, 8080);
    }

    #[test]
    fn separate_and_inline_values_are_accepted() {
        let options = run(&[
            "--config",
            "/etc/rsp/config.toml",
            "--port",
            "18080",
            "--host=127.0.0.1",
            "--mode",
            "intranet",
        ]);
        assert_eq!(
            options.overrides.config_path(),
            Some(PathBuf::from("/etc/rsp/config.toml").as_path())
        );
        let mut config = rsp_config::Config::default();
        options.overrides.apply(&mut config);
        assert_eq!(config.server.port, 18080);
        assert_eq!(config.server.host, "127.0.0.1");
        assert_eq!(config.deployment.mode, DeploymentMode::Intranet);
    }

    #[test]
    fn help_and_version_are_terminal() {
        let help = parse_error(&["--help"]);
        assert_eq!(help.kind(), ErrorKind::DisplayHelp);
        assert!(!help.use_stderr());
        let version = parse_error(&["-V"]);
        assert_eq!(version.kind(), ErrorKind::DisplayVersion);
        assert!(version.render().to_string().contains("rsp-server 0.1.0"));
    }

    #[test]
    fn invalid_values_are_reported() {
        assert_eq!(
            parse_error(&["--port", "70000"]).kind(),
            ErrorKind::ValueValidation
        );
        assert_eq!(
            parse_error(&["--mode", "offline"]).kind(),
            ErrorKind::ValueValidation
        );
        assert_eq!(
            parse_error(&["--worker-only"]).kind(),
            ErrorKind::UnknownArgument
        );
    }

    #[test]
    fn config_flag_accepts_short_and_alias_forms() {
        let short = run(&["-c", "/etc/rsp/config.toml"]);
        assert_eq!(
            short.overrides.config_path(),
            Some(PathBuf::from("/etc/rsp/config.toml").as_path())
        );
        let alias = run(&["--conf=/etc/rsp/config.toml"]);
        assert_eq!(
            alias.overrides.config_path(),
            Some(PathBuf::from("/etc/rsp/config.toml").as_path())
        );
        let full = run(&["--config", "/etc/rsp/config.toml"]);
        assert_eq!(
            full.overrides.config_path(),
            Some(PathBuf::from("/etc/rsp/config.toml").as_path())
        );
    }

    #[test]
    fn print_config_is_a_flag() {
        assert!(run(&["--print-config"]).print_config);
    }
}
