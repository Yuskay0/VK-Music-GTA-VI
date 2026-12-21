//! Network-level ad and promo request blocker for the embedded VK Music WebView2 host.
//! Matches known VK / Mail.ru / Yandex / Google ad hosts and VK promo/ad endpoints.

const AD_HOSTS: &[&str] = &[
    "ad.mail.ru",
    "ads.vk.com",
    "target.my.com",
    "r.mail.ru",
    "rs.mail.ru",
    "top-fwz1.mail.ru",
    "an.yandex.ru",
    "mc.yandex.ru",
    "adfox.ru",
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
];

const AD_SUBSTRINGS: &[&str] = &[
    "/al_audio.php?act=need_show_promo",
    "/al_audio.php?act=ad_",
    "/al_video.php?act=ads_stat",
    "/ads_rotate.php",
    "/rbadman-html5",
    "mail.ru/k?",
];

/// Extract the lowercase ASCII host from an HTTP(S) URL without external URL-parsing crates.
pub fn extract_host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = host_port.split(':').next()?;
    if host.is_empty() { None } else { Some(host) }
}

/// Returns true if `url` should be intercepted and replaced with an empty JSON response when adblock is enabled.
pub fn should_block(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if let Some(host) = extract_host(&lower) {
        if AD_HOSTS.iter().any(|&ad| host == ad || host.ends_with(&format!(".{ad}"))) {
            return true;
        }
    }
    AD_SUBSTRINGS.iter().any(|&pat| lower.contains(pat))
}

/// Allowed navigation hosts inside the embedded VK Music WebView2 window.
/// External links (outside VK / VK ID / Mail / OK auth flows) open in the user's default browser.
pub fn is_vk_navigation_host(url: &str) -> bool {
    if url.eq_ignore_ascii_case("about:blank") {
        return true;
    }
    let lower = url.to_ascii_lowercase();
    let Some(host) = extract_host(&lower) else { return false };
    const ALLOWED: &[&str] = &[
        "vk.com",
        "vk.ru",
        "vk.id",
        "vk.me",
        "vk.cc",
        "userapi.com",
        "mail.ru",
        "ok.ru",
        "localhost",
    ];
    ALLOWED.iter().any(|&d| host == d || host.ends_with(&format!(".{d}")))
}

/// Returns true if the URL is a VK Music page worth remembering across launches.
pub fn is_vk_music_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let Some(host) = extract_host(&lower) else { return false };
    let is_vk = matches!(host, "vk.com" | "vk.ru" | "m.vk.com" | "m.vk.ru");
    is_vk && (lower.contains("/music") || lower.contains("/audios"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_known_ad_domains_and_subdomains() {
        assert!(should_block("https://ads.vk.com/pixel?id=1"));
        assert!(should_block("https://sub.ad.mail.ru/js/sdk.js"));
        assert!(should_block("https://top-fwz1.mail.ru/counter"));
        assert!(should_block("https://pagead2.googlesyndication.com/pagead/js"));
        assert!(should_block("https://vk.com/al_audio.php?act=need_show_promo&al=1"));
        assert!(should_block("https://vk.com/al_audio.php?act=ad_event"));
        assert!(should_block("https://vk.com/ads_rotate.php?act=al_update_ad"));
    }

    #[test]
    fn allows_vk_music_and_media_streams() {
        assert!(!should_block("https://vk.com/music"));
        assert!(!should_block("https://vk.com/al_audio.php?act=reload_audios"));
        assert!(!should_block("https://sun9-12.userapi.com/impf/cover.jpg"));
        assert!(!should_block("https://cs9-1v4.vkuseraudio.net/p1/audio.m3u8"));
    }

    #[test]
    fn validates_navigation_and_music_urls() {
        assert!(is_vk_navigation_host("https://vk.com/music"));
        assert!(is_vk_navigation_host("https://id.vk.com/auth"));
        assert!(is_vk_navigation_host("https://m.vk.ru/audios123"));
        assert!(!is_vk_navigation_host("https://example.com/phish"));
        assert!(is_vk_music_url("https://vk.com/music"));
        assert!(is_vk_music_url("https://vk.ru/audios123456"));
        assert!(!is_vk_music_url("https://id.vk.com/auth"));
    }
}
