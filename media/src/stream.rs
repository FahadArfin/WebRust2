use url::Url;

/// Returns the canonical website address for Astra's lightweight player.
pub fn player(input: &Url) -> Option<Url> {
    if input.scheme() != "https"
        || input.port().is_some()
        || !input.username().is_empty()
        || input.password().is_some()
        || input.fragment().is_some()
    {
        return None;
    }

    match input.host_str()? {
        "youtube.com" | "www.youtube.com" | "m.youtube.com" => {
            let id = match input.path() {
                "/watch" => input.query()?.strip_prefix("v=")?,
                path if input.query().is_none() => path
                    .strip_prefix("/shorts/")
                    .or_else(|| path.strip_prefix("/live/"))?,
                _ => return None,
            };
            youtube(id)
        }
        "youtu.be" if input.query().is_none() => youtube(input.path().strip_prefix('/')?),
        "twitch.tv" | "www.twitch.tv" | "m.twitch.tv" if input.query().is_none() => {
            let channel = input.path().strip_prefix('/')?;
            if let Some(id) = channel.strip_prefix("videos/") {
                if (1..=20).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_digit()) {
                    return Url::parse(&format!("https://www.twitch.tv/videos/{id}")).ok();
                }
                return None;
            }
            twitch(channel.strip_suffix('/').unwrap_or(channel))
        }
        _ => None,
    }
}

fn youtube(id: &str) -> Option<Url> {
    if id.len() != 11
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return None;
    }
    Url::parse(&format!("https://www.youtube.com/watch?v={id}")).ok()
}

fn twitch(channel: &str) -> Option<Url> {
    if !(1..=25).contains(&channel.len())
        || !channel
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }

    let channel = channel.to_ascii_lowercase();
    // Match the reserved channel names recognized by Astra's player model.
    if matches!(
        channel.as_str(),
        "directory"
            | "downloads"
            | "settings"
            | "subscriptions"
            | "wallet"
            | "search"
            | "videos"
            | "inventory"
            | "following"
            | "login"
            | "signup"
            | "turbo"
            | "drops"
            | "friends"
            | "messages"
            | "payments"
            | "jobs"
            | "store"
            | "broadcast"
            | "dashboard"
            | "team"
            | "moderator"
            | "p"
            | "browse"
    ) {
        return None;
    }
    Url::parse(&format!("https://www.twitch.tv/{channel}")).ok()
}

#[cfg(test)]
mod tests {
    use super::player;
    use url::Url;

    #[test]
    fn canonicalizes_direct_channel_and_video_links() {
        let video = "https://www.youtube.com/watch?v=aB_0z-4Kp2Q";
        let channel = "https://www.twitch.tv/example_channel";
        for (input, expected) in [
            (video, video),
            ("https://m.youtube.com/watch?v=aB_0z-4Kp2Q", video),
            ("https://youtu.be/aB_0z-4Kp2Q", video),
            ("https://youtube.com/shorts/aB_0z-4Kp2Q", video),
            (channel, channel),
            ("https://m.twitch.tv/Example_Channel/", channel),
        ] {
            let result = player(&Url::parse(input).unwrap()).unwrap();
            assert_eq!(result.as_str(), expected);
        }
    }

    #[test]
    fn rejects_unsupported_routes_origins_and_parameters() {
        for input in [
            "http://www.twitch.tv/example_channel",
            "https://www.twitch.tv:8443/example_channel",
            "https://www.twitch.tv.example.org/example_channel",
            "https://user@www.twitch.tv/example_channel",
            "https://user:password@www.twitch.tv/example_channel",
            "https://www.twitch.tv/directory",
            "https://www.twitch.tv/DoWnLoAdS",
            "https://www.twitch.tv/videos/123x",
            "https://www.twitch.tv/example_channel/clip/example",
            "https://www.twitch.tv/example_channel//",
            "https://www.twitch.tv/%65xample_channel",
            "https://www.twitch.tv/example_channel?token=secret",
            "https://www.twitch.tv/example_channel#secret",
            "https://youtu.be/aB_0z-4Kp2Q?si=secret",
            "https://www.youtube.com/shorts/aB_0z-4Kp2Q?",
            "https://www.youtube.com/watch",
            "https://www.youtube.com/watch?v=too_short",
            "https://www.youtube.com/watch?v=aB_0z-4Kp2Q&",
            "https://www.youtube.com/watch?v=aB_0z-4Kp2Q&v=aB_0z-4Kp2Q",
            "https://www.youtube.com/watch?v=aB_0z-4Kp2Q&list=example",
            "https://www.youtube.com/watch?v=%61B_0z-4Kp2Q",
            "https://www.youtube.com/embed/aB_0z-4Kp2Q",
            "https://www.youtube-nocookie.com/shorts/aB_0z-4Kp2Q",
        ] {
            assert!(player(&Url::parse(input).unwrap()).is_none(), "{input}");
        }
    }
}
