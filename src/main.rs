//! WebRust2's out-of-process Servo backend. No WebView2, web-accessible
//! command channel, inherited browser profile or remote debugging port.
mod job;

use std::{
    env,
    io::{self, Error, ErrorKind},
    process::{Command, ExitCode, Stdio},
};
use url::{Host, Url};

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidInput, "Expected [--headless] followed by one HTTPS URL or a numeric loopback HTTP URL, without credentials")
}

fn destination(input: &str) -> io::Result<Url> {
    if input.len() > 8192
        || input.chars().any(|c| c.is_control() || c == '\\')
        || !input.starts_with("https://") && !input.starts_with("http://")
    {
        return Err(invalid());
    }
    let authority = input
        .split_once("://")
        .ok_or_else(invalid)?
        .1
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(invalid());
    }
    let url = Url::parse(input).map_err(|_| invalid())?;
    let local = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(_)) => false,
        None => return Err(invalid()),
    };
    if !url.username().is_empty() || url.password().is_some() || url.scheme() != "https" && !local {
        return Err(invalid());
    }
    Ok(url)
}

fn run() -> io::Result<ExitCode> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let (headless, input) = match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("WebRust2 {} / Servo 0.9.0", env!("CARGO_PKG_VERSION"));
            return Ok(ExitCode::SUCCESS);
        }
        [address] => (false, address),
        [flag, address] if flag == "--headless" => (true, address),
        _ => return Err(invalid()),
    };
    let url = destination(input.to_str().ok_or_else(invalid)?)?;
    let folder = env::current_exe()?
        .parent()
        .ok_or_else(invalid)?
        .join("servo");
    let engine = folder.join("servoshell.exe");
    if !engine.is_file() || !folder.join("resources").is_dir() {
        return Err(Error::new(
            ErrorKind::NotFound,
            "Install the verified Servo runtime next to WebRust2 with scripts/runtime.ps1",
        ));
    }

    // The configuration directory is fresh even for simultaneous launches.
    // A Windows job controls process lifetime, not browser sandboxing.
    let scratch = tempfile::Builder::new().prefix("webrust2-").tempdir()?;
    let mut cmd = Command::new(engine);
    cmd.current_dir(&folder)
        .stdin(Stdio::null())
        .arg("--config-dir")
        .arg(scratch.path())
        .args(["--layout-threads", "2"]);
    if headless {
        cmd.args(["--headless", "--exit"]);
    }
    // Avoid loading third-party GStreamer plugins or sharing its registry.
    cmd.env_remove("GST_PLUGIN_PATH")
        .env_remove("GST_PLUGIN_PATH_1_0")
        .env_remove("GST_PLUGIN_SYSTEM_PATH")
        .env_remove("GST_PLUGIN_SYSTEM_PATH_1_0")
        .env_remove("GST_PLUGIN_SCANNER")
        .env_remove("GST_PLUGIN_SCANNER_1_0")
        .env("GST_REGISTRY", scratch.path().join("registry.bin"))
        .env_remove("GST_REGISTRY_1_0")
        .arg(url.as_str());
    let status = job::run(&mut cmd)?;
    scratch.close()?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("WebRust2: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_web_and_fixtures() {
        for s in [
            "https://example.org/a?b=c",
            "http://127.0.0.1:8457/",
            "http://[::1]/",
        ] {
            assert!(destination(s).is_ok());
        }
    }
    #[test]
    fn rejects_non_web_inputs_and_switches() {
        for s in [
            "file:///C:/a",
            "data:text/plain,hey",
            "--devtools",
            "http://example.org",
            "https://foo:bar@example.org",
            "https://@example.org",
            "https:///a",
            "https://a\nb",
            "https://a\\b",
            "http://127.0.0.1.example.org/",
        ] {
            assert!(destination(s).is_err());
        }
    }
}
