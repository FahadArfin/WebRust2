//! A single script-free, locally served document around an official provider frame.
//! Only a validated provider identifier can reach the HTML or frame URL.
pub mod loopback;
mod stream;
use url::Url;

pub const HOST: &str = "io.github.fahadarfin.astrabrowser";
pub const ROOT: &str = "https://io.github.fahadarfin.astrabrowser/";
pub const HEADERS: &str = "Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: strict-origin-when-cross-origin\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; frame-src https://www.youtube.com https://player.twitch.tv; frame-ancestors 'none'; base-uri 'none'; form-action 'none'\r\n";
pub const COMPACT: &str = "--js-flags=--optimize-for-size";

#[derive(Clone, Debug)]
pub struct Player {
    kind: &'static str,
    id: String,
}

impl Player {
    pub fn parse(raw: &str) -> Option<Self> {
        if raw.len() > 8192
            || !raw.is_ascii()
            || raw
                .bytes()
                .any(|c| c <= b' ' || matches!(c, b'\\' | b'@' | b'%' | 127))
            || raw.contains("/.")
            || !raw.starts_with("https://")
            || raw.starts_with("https:///")
        {
            return None;
        }
        let canonical = stream::player(&Url::parse(raw).ok()?)?;
        let (kind, id) = match canonical.host_str()? {
            "www.youtube.com" => ("youtube", canonical.query()?.strip_prefix("v=")?),
            "www.twitch.tv" if canonical.path().starts_with("/videos/") => {
                ("vod", canonical.path().strip_prefix("/videos/")?)
            }
            "www.twitch.tv" => ("twitch", canonical.path().strip_prefix('/')?),
            _ => return None,
        };
        Some(Self {
            kind,
            id: id.into(),
        })
    }
    pub fn address(&self) -> String {
        format!("{ROOT}{}/{}", self.kind, self.id)
    }
    pub fn website(&self) -> String {
        match self.kind {
            "youtube" => format!("https://www.youtube.com/watch?v={}", self.id),
            "vod" => format!("https://www.twitch.tv/videos/{}", self.id),
            _ => format!("https://www.twitch.tv/{}", self.id),
        }
    }
    pub fn embed(&self) -> String {
        match self.kind {
            "youtube" => format!(
                "https://www.youtube.com/embed/{}?playsinline=1&autoplay=1",
                self.id
            ),
            "vod" => format!(
                "https://player.twitch.tv/?autoplay=true&parent={HOST}&video=v{}",
                self.id
            ),
            _ => format!(
                "https://player.twitch.tv/?autoplay=true&channel={}&parent={HOST}",
                self.id
            ),
        }
    }
    pub fn document(&self) -> String {
        let (service, w, h) = match self.kind {
            "youtube" => ("YouTube", 200, 200),
            "vod" => ("Twitch video", 400, 300),
            _ => ("Twitch", 400, 300),
        };
        let id = &self.id;
        let src = self.embed().replace('&', "&amp;");
        format!(
            r#"<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="referrer" content="strict-origin-when-cross-origin">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{service} · {id} · Lightweight player</title>
<style>html,body{{margin:0;background:#090b10;height:100%}}iframe{{display:block;border:0;width:100%;height:100%;min-width:{w}px;min-height:{h}px}}</style>
<iframe name="astra-player" title="{service} · {id}" src="{src}" allow="autoplay; fullscreen; picture-in-picture; encrypted-media" allowfullscreen></iframe></html>"#
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script_free_one_frame() {
        for (raw, route) in [
            ("https://youtu.be/8aGhZQkoFbQ", "youtube/8aGhZQkoFbQ"),
            (
                "https://www.youtube.com/live/8aGhZQkoFbQ",
                "youtube/8aGhZQkoFbQ",
            ),
            (
                "https://www.twitch.tv/CritterVision",
                "twitch/crittervision",
            ),
            ("https://www.twitch.tv/videos/123", "vod/123"),
        ] {
            let p = Player::parse(raw).unwrap();
            assert_eq!(p.address(), format!("{ROOT}{route}"));
            assert_eq!(Player::parse(&p.website()).unwrap().embed(), p.embed());
            let html = p.document();
            assert!(!html.contains("<script"));
            assert_eq!(html.matches("<iframe ").count(), 1);
            assert!(html.contains(&p.embed().replace('&', "&amp;")));
        }
        for bad in [
            "https://@twitch.tv/a",
            "https:///twitch.tv/a",
            "https://twitch.tv/a?key=secret",
            "https://twitch.tv/s/../a",
            "https://www.twitch.tv/%61",
            "https://youtu.be/8aGhZQkoFbQ#test",
        ] {
            assert!(Player::parse(bad).is_none());
        }
    }
}
