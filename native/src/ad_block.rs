// SPDX-License-Identifier: MPL-2.0

use std::rc::Rc;

use servo::{UserContentManager, UserScript, WebResourceLoad, WebResourceResponse};
use url::Url;

// Mirrors Astra's reviewed AD_HOSTS in crates/engine/src/filter.rs.
const AD_HOSTS: &[&str] = &[
    "aax.media.net",
    "adform.net",
    "adition.com",
    "adnimation.com",
    "adnxs.com",
    "adroll.com",
    "ads-api.twitch.tv",
    "ads.amazon.com",
    "ads.linkedin.com",
    "ads.pinterest.com",
    "ads.reddit.com",
    "ads.snapchat.com",
    "ads.tiktok.com",
    "ads.twitch.tv",
    "ads.twitter.com",
    "ads.x.com",
    "ads.yahoo.com",
    "ads.youtube.com",
    "adsafeprotected.com",
    "adserver.adtechus.com",
    "adserver.com",
    "adserver.yahoo.com",
    "adservice.google.ca",
    "adservice.google.co.uk",
    "adservice.google.com",
    "adservice.google.de",
    "adservice.google.fr",
    "adsrvr.org",
    "adsymptotic.com",
    "adtech.de",
    "advertising.com",
    "adzerk.com",
    "adzerk.net",
    "amazon-adsystem.com",
    "bidder.criteo.com",
    "bidr.io",
    "bidswitch.net",
    "carbonads.net",
    "casalemedia.com",
    "contextweb.com",
    "criteo.net",
    "delivery.criteo.com",
    "doubleclick.net",
    "doubleverify.com",
    "e-planning.net",
    "flashtalking.com",
    "googleadservices.com",
    "googlesyndication.com",
    "googletagservices.com",
    "gumgum.com",
    "indexww.com",
    "lijit.com",
    "mgid.com",
    "moatads.com",
    "onetag-sys.com",
    "openx.net",
    "outbrain.com",
    "pubmatic.com",
    "revcontent.com",
    "rubiconproject.com",
    "sharethrough.com",
    "smartadserver.com",
    "smartclip.net",
    "spotxchange.com",
    "stickyadstv.com",
    "taboola.com",
    "teads.tv",
    "triplelift.com",
    "vidazoo.com",
    "videoadex.com",
    "webads.eu",
    "yieldmo.com",
    "yieldoptimizer.com",
    "zedo.com",
];

fn is_x(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("x.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

pub(super) fn enabled_for(url: &Url) -> bool {
    is_x(url)
        && std::env::var_os("WEBRUST2_BLOCK_ADS").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn matches_ad_request(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = url.domain() else {
        return false;
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    std::iter::once(host)
        .chain(host.match_indices('.').map(|(index, _)| &host[index + 1..]))
        .any(|suffix| AD_HOSTS.binary_search(&suffix).is_ok())
}

pub(super) fn intercept(load: WebResourceLoad) {
    let request = load.request();
    let url = request.url.as_url();
    if !request.is_for_main_frame && matches_ad_request(url) {
        let response = WebResourceResponse::new(url.clone());
        load.intercept(response).cancel();
    }
}

pub(super) fn add_timeline_filter(content: &UserContentManager) {
    content.add_script(Rc::new(UserScript::from(include_str!("x_ad_slots.js"))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reviewed_domain_suffixes_match() {
        assert!(AD_HOSTS.windows(2).all(|hosts| hosts[0] < hosts[1]));
        for host in AD_HOSTS {
            for source in [format!("https://{host}"), format!("http://a.b.{host}./")] {
                assert!(
                    matches_ad_request(&Url::parse(&source).unwrap()),
                    "{source}"
                );
            }
            for source in [
                format!("https://fake{host}/"),
                format!("https://{host}.example/"),
            ] {
                assert!(
                    !matches_ad_request(&Url::parse(&source).unwrap()),
                    "{source}"
                );
            }
        }
        for source in [
            "https://x.com/i/api/graphql/test/HomeTimeline",
            "https://pbs.twimg.com/media/ad.jpg",
            "https://video.twimg.com/ad.mp4",
            "https://x.com/ads.x.com",
            "wss://ads.x.com/",
        ] {
            assert!(
                !matches_ad_request(&Url::parse(source).unwrap()),
                "{source}"
            );
        }
    }

    #[test]
    fn timeline_filter_is_scoped_to_x_https() {
        assert!(is_x(&Url::parse("https://x.com/home").unwrap()));
        for source in [
            "http://x.com/",
            "https://x.com.example.org/",
            "https://ads.x.com/",
            "https://x.com:8080/",
            "https://user@x.com/",
        ] {
            assert!(!is_x(&Url::parse(source).unwrap()), "{source}");
        }
    }
}
