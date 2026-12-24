use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use anyhow::Context;
use iroh::endpoint::RelayMode;
use protocol::{default_n0_relay_mode, Discoverability, RelayModeOption};

const DEFAULT_MAX_RECEIVE_BYTES: u64 = 50 * 1024 * 1024 * 1024;
const DEFAULT_MIN_FREE_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub data_dir: PathBuf,
    pub inbox_dir: PathBuf,
    pub http_addr: SocketAddr,
    pub device_name: Option<String>,
    pub discoverability: Discoverability,
    pub pair_ttl_secs: u64,
    pub open_pairing_on_start: bool,
    pub web_token: Option<String>,
    pub relay_url: Option<String>,
    pub max_receive_bytes: u64,
    pub min_free_bytes: u64,
}

impl ServerConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        let data_dir = env_non_empty("DASHBEAM_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/data"));
        let inbox_dir = env_non_empty("DASHBEAM_INBOX_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("inbox"));

        let bind_ip: IpAddr = env_non_empty("DASHBEAM_HTTP_BIND")
            .unwrap_or_else(|| "0.0.0.0".to_string())
            .parse()
            .context("invalid DASHBEAM_HTTP_BIND IP address")?;
        let port: u16 = env_non_empty("DASHBEAM_HTTP_PORT")
            .unwrap_or_else(|| "8080".to_string())
            .parse()
            .context("invalid DASHBEAM_HTTP_PORT")?;

        let device_name = env_non_empty("DASHBEAM_DEVICE_NAME");
        let discoverability = parse_discoverability(
            env_non_empty("DASHBEAM_DISCOVERABILITY")
                .as_deref()
                .unwrap_or("paired"),
        )?;

        let pair_ttl_secs = env_non_empty("DASHBEAM_PAIR_TTL_SECS")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(300)
            .clamp(30, 3600);

        let open_pairing_on_start = env_bool("DASHBEAM_OPEN_PAIRING_ON_START");
        let web_token = env_non_empty("DASHBEAM_WEB_TOKEN");
        if let Some(token) = &web_token {
            anyhow::ensure!(
                token.len() >= 16,
                "DASHBEAM_WEB_TOKEN must contain at least 16 characters"
            );
        }
        anyhow::ensure!(
            bind_ip.is_loopback() || web_token.is_some(),
            "DASHBEAM_WEB_TOKEN is required when DASHBEAM_HTTP_BIND is not loopback"
        );
        let relay_url = env_non_empty("DASHBEAM_RELAY_URL");
        let max_receive_bytes = env_u64(
            "DASHBEAM_MAX_RECEIVE_BYTES",
            DEFAULT_MAX_RECEIVE_BYTES,
            1,
        )?;
        let min_free_bytes = env_u64(
            "DASHBEAM_MIN_FREE_BYTES",
            DEFAULT_MIN_FREE_BYTES,
            0,
        )?;

        Ok(Self {
            data_dir,
            inbox_dir,
            http_addr: SocketAddr::new(bind_ip, port),
            device_name,
            discoverability,
            pair_ttl_secs,
            open_pairing_on_start,
            web_token,
            relay_url,
            max_receive_bytes,
            min_free_bytes,
        })
    }

    pub fn relay_mode(&self) -> anyhow::Result<RelayMode> {
        match &self.relay_url {
            Some(raw) => {
                let parsed: iroh::RelayUrl = raw
                    .parse()
                    .with_context(|| format!("invalid DASHBEAM_RELAY_URL: {raw}"))?;
                Ok(RelayModeOption::Custom {
                    urls: vec![parsed],
                    auth_token: None,
                }
                .into())
            }
            None => Ok(default_n0_relay_mode()),
        }
    }

    pub fn relay_mode_option(&self) -> anyhow::Result<RelayModeOption> {
        match &self.relay_url {
            Some(raw) => {
                let parsed: iroh::RelayUrl = raw
                    .parse()
                    .with_context(|| format!("invalid DASHBEAM_RELAY_URL: {raw}"))?;
                Ok(RelayModeOption::Custom {
                    urls: vec![parsed],
                    auth_token: None,
                })
            }
            None => Ok(RelayModeOption::Default),
        }
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn env_bool(key: &str) -> bool {
    matches!(
        env_non_empty(key).as_deref(),
        Some("1" | "true" | "TRUE" | "yes" | "YES")
    )
}

fn env_u64(key: &str, default: u64, minimum: u64) -> anyhow::Result<u64> {
    let Some(raw) = env_non_empty(key) else {
        return Ok(default);
    };
    let value = raw
        .parse::<u64>()
        .with_context(|| format!("invalid {key}"))?;
    anyhow::ensure!(value >= minimum, "{key} must be at least {minimum}");
    Ok(value)
}

fn parse_discoverability(raw: &str) -> anyhow::Result<Discoverability> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "everyone" | "all" => Ok(Discoverability::Everyone),
        "paired" | "paired-only" | "paired_only" => Ok(Discoverability::PairedOnly),
        "off" | "none" | "disabled" => Ok(Discoverability::Off),
        other => anyhow::bail!(
            "invalid DASHBEAM_DISCOVERABILITY '{other}' (expected everyone, paired, or off)"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_discoverability_variants() {
        assert!(matches!(
            parse_discoverability("everyone").unwrap(),
            Discoverability::Everyone
        ));
        assert!(matches!(
            parse_discoverability("paired").unwrap(),
            Discoverability::PairedOnly
        ));
        assert!(matches!(
            parse_discoverability("paired-only").unwrap(),
            Discoverability::PairedOnly
        ));
        assert!(matches!(
            parse_discoverability("off").unwrap(),
            Discoverability::Off
        ));
        assert!(parse_discoverability("bogus").is_err());
    }
}
