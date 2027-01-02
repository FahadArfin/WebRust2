// SPDX-License-Identifier: MPL-2.0

use url::Url;

pub(super) fn allows_navigation(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("x.com")
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
}

// Keep user-supplied query strings and fragments outside the control pipe.
// X's own same-origin navigations can still use these during sign-in.
pub(super) fn allows_launch(url: &Url) -> bool {
    allows_navigation(url) && url.query().is_none() && url.fragment().is_none()
}

pub(super) fn options() -> servo::Opts {
    // Tabs reuse one Servo instance, including its cookie jar and Web Storage.
    // Without a config directory, Servo keeps those stores in memory.
    servo::Opts {
        config_dir: None,
        ..servo::Opts::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permits_site_owned_navigation_parameters_inside_servo() {
        let url = Url::parse("https://x.com/i/flow/login?return=%2Fhome#step").unwrap();
        assert!(allows_navigation(&url));
        assert!(!allows_launch(&url));
        assert!(options().config_dir.is_none());
    }
}
