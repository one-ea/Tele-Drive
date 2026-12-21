use std::{
    error::Error,
    fs,
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::i18n::message;

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Direct,
    Socks5,
    Http,
    Mtproto,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub mode: Mode,
    pub server: Option<String>,
    pub port: Option<u16>,
    pub username_env: Option<String>,
    pub password_env: Option<String>,
    pub secret_env: Option<String>,
}

impl Config {
    pub fn validate(&self) -> Result<(), Box<dyn Error>> {
        let invalid = || message("error.network_config");
        if matches!(self.mode, Mode::Direct) {
            if self.server.is_some()
                || self.port.is_some()
                || self.username_env.is_some()
                || self.password_env.is_some()
                || self.secret_env.is_some()
            {
                return Err(invalid().into());
            }
            return Ok(());
        }
        let server = self.server.as_deref().ok_or_else(invalid)?;
        if server.is_empty()
            || server.len() > 253
            || server.chars().any(|ch| {
                ch.is_whitespace() || ch.is_control() || matches!(ch, '/' | '\\' | '@' | '?' | '#')
            })
            || server.contains("://")
            || self.port.is_none_or(|port| port == 0)
        {
            return Err(invalid().into());
        }
        if server.contains(':') && server.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(invalid().into());
        }
        for name in [&self.username_env, &self.password_env, &self.secret_env]
            .into_iter()
            .flatten()
        {
            if name.is_empty()
                || !name.bytes().enumerate().all(|(index, ch)| {
                    ch == b'_' || ch.is_ascii_alphabetic() || (index > 0 && ch.is_ascii_digit())
                })
            {
                return Err(invalid().into());
            }
        }
        match self.mode {
            Mode::Mtproto
                if self.secret_env.is_none()
                    || self.username_env.is_some()
                    || self.password_env.is_some() =>
            {
                return Err(invalid().into());
            }
            Mode::Socks5 | Mode::Http
                if self.secret_env.is_some()
                    || self.username_env.is_some() != self.password_env.is_some() =>
            {
                return Err(invalid().into());
            }
            _ => {}
        }
        Ok(())
    }

    pub fn load(root: &Path) -> Result<Self, Box<dyn Error>> {
        match fs::File::open(root.join("network.json")) {
            Ok(file) => parse_input(file),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, root: &Path) -> Result<(), Box<dyn Error>> {
        self.validate()?;
        fs::create_dir_all(root)?;
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer_pretty(file.as_file_mut(), self)?;
        file.as_file_mut().write_all(b"\n")?;
        file.as_file_mut().sync_all()?;
        file.persist(root.join("network.json"))?;
        Ok(())
    }

    pub fn summary(&self) -> Value {
        json!({"mode": self.mode, "server": self.server, "port": self.port,
            "authentication": self.username_env.is_some() || self.secret_env.is_some(),
            "automatic_direct_fallback": false})
    }

    pub fn proxy(&self) -> Result<Value, Box<dyn Error>> {
        self.validate()?;
        fn variable(name: &Option<String>) -> Result<String, Box<dyn Error>> {
            match name {
                Some(name) => std::env::var(name)
                    .ok()
                    .filter(|value| !value.is_empty() && !value.contains('\0'))
                    .ok_or_else(|| message("error.proxy_credentials").into()),
                None => Ok(String::new()),
            }
        }
        let kind = match self.mode {
            Mode::Direct => return Ok(Value::Null),
            Mode::Socks5 => {
                json!({"@type":"proxyTypeSocks5", "username":variable(&self.username_env)?, "password":variable(&self.password_env)?})
            }
            Mode::Http => {
                json!({"@type":"proxyTypeHttp", "username":variable(&self.username_env)?, "password":variable(&self.password_env)?, "http_only":false})
            }
            Mode::Mtproto => {
                json!({"@type":"proxyTypeMtproto", "secret":variable(&self.secret_env)?})
            }
        };
        Ok(json!({"@type":"proxy", "server":self.server, "port":self.port, "type":kind}))
    }

    pub fn request(&self) -> Result<Value, Box<dyn Error>> {
        let proxy = self.proxy()?;
        Ok(if proxy.is_null() {
            json!({"@type":"disableProxy", "@extra":"network"})
        } else {
            json!({"@type":"addProxy", "proxy":proxy, "enable":true, "@extra":"network"})
        })
    }

    pub fn endpoint_check(&self, timeout: Duration) -> Value {
        let (Some(server), Some(port)) = (&self.server, self.port) else {
            return json!({"status":"not_applicable"});
        };
        let started = Instant::now();
        // Name resolution is isolated so OS DNS stalls cannot hold the CLI open.
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let server = server.clone();
        std::thread::spawn(move || {
            let addresses = (server.as_str(), port)
                .to_socket_addrs()
                .map(|values| values.collect::<Vec<_>>());
            let _ = sender.send(addresses);
        });
        let addresses = match receiver.recv_timeout(timeout) {
            Ok(Ok(addresses)) if !addresses.is_empty() => addresses,
            Ok(_) => return json!({"status":"dns_failed"}),
            Err(_) => return json!({"status":"timeout", "stage":"dns"}),
        };
        let mut last_error = None;
        for address in addresses {
            let Some(remaining) = timeout
                .checked_sub(started.elapsed())
                .filter(|remaining| !remaining.is_zero())
            else {
                break;
            };
            match TcpStream::connect_timeout(&address, remaining) {
                Ok(stream) => {
                    drop(stream);
                    return json!({"status":"reachable", "address":address.ip().to_string(), "elapsed_ms":started.elapsed().as_millis()});
                }
                Err(error) => last_error = error.raw_os_error(),
            }
        }
        json!({"status":"unreachable", "os_code":last_error, "elapsed_ms":started.elapsed().as_millis()})
    }
}

// Keep parsing errors free of the supplied JSON, which may accidentally contain secrets.
pub fn parse_input(mut input: impl Read) -> Result<Config, Box<dyn Error>> {
    let mut bytes = Vec::new();
    input.by_ref().take(16_385).read_to_end(&mut bytes)?;
    if bytes.len() > 16_384 {
        return Err(message("error.network_config").into());
    }
    let config: Config =
        serde_json::from_slice(&bytes).map_err(|_| message("error.network_config"))?;
    config.validate()?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_config_and_keeps_previous_settings() -> Result<(), Box<dyn Error>> {
        let root = tempfile::tempdir()?;
        let config =
            parse_input(br#"{"mode":"socks5","server":"127.0.0.1","port":1080}"#.as_slice())?;
        config.save(root.path())?;
        for input in [
            r#"{"mode":"socks5","server":"user:secret@host","port":1080}"#,
            r#"{"mode":"direct","port":1080}"#,
            r#"{"mode":"http","server":"host","port":0}"#,
            r#"{"mode":"mtproto","server":"host","port":443}"#,
            r#"{"mode":"http","server":"host","port":80,"password":"secret"}"#,
        ] {
            assert!(parse_input(input.as_bytes()).is_err());
        }
        assert_eq!(Config::load(root.path())?.summary()["port"], 1080);
        Config::default().save(root.path())?;
        assert_eq!(
            Config::load(root.path())?.request()?["@type"],
            "disableProxy"
        );
        assert!(!root.path().join("metadata.db").exists());
        let mut large = br#"{"mode":"direct"}"#.to_vec();
        large.resize(16_385, b' ');
        assert!(parse_input(large.as_slice()).is_err());
        let http = parse_input(br#"{"mode":"http","server":"::1","port":8080}"#.as_slice())?;
        assert_eq!(http.request()?["proxy"]["type"]["http_only"], false);
        Ok(())
    }

    #[test]
    fn tcp_reachability_does_not_claim_telegram_connectivity() -> Result<(), Box<dyn Error>> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let config = Config {
            mode: Mode::Socks5,
            server: Some("127.0.0.1".into()),
            port: Some(port),
            ..Default::default()
        };
        assert_eq!(
            config.endpoint_check(Duration::from_secs(1))["status"],
            "reachable"
        );
        assert_eq!(
            config.request()?["proxy"]["type"]["@type"],
            "proxyTypeSocks5"
        );
        drop(listener);
        assert_eq!(
            config.endpoint_check(Duration::from_secs(1))["status"],
            "unreachable"
        );
        Ok(())
    }
}
