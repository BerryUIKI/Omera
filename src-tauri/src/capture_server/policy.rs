//! Request validation for the loopback capture endpoint.
//!
//! Everything here is pure so the security properties the endpoint promises —
//! loopback-only URLs, no redirects into private ranges, a hard body cap,
//! magic-byte agreement — can be tested without opening a socket.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::time::Duration;

/// Largest body the endpoint will accept, in bytes.
pub const MAX_BODY_BYTES: u64 = 64 * 1024 * 1024;

/// Minimum capture-extension version the endpoint still accepts.
///
/// The extension reports its own version; a lower one is answered with this
/// value so the toast and Settings can say "outdated extension".
pub const MIN_EXTENSION_VERSION: &str = "0.9.0";

/// The protocol version of the capture route itself.
pub const ENDPOINT_VERSION: u32 = 1;

/// How many redirects the URL fetch follows before giving up.
pub const MAX_REDIRECTS: usize = 3;

/// Why a capture request was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureRejection {
    /// The request carries no bearer token.
    MissingToken,
    /// The token does not match, or was revoked.
    InvalidToken,
    /// The body is larger than [`MAX_BODY_BYTES`].
    TooLarge,
    /// The declared content type is not an image or video.
    UnsupportedType,
    /// The bytes do not match any container Omera can index.
    UnsupportedContent,
    /// The URL is not http(s), or resolves to a private address.
    ForbiddenUrl(&'static str),
    /// The destination folder is linked or missing.
    BadDestination(String),
    /// The caller's extension is older than [`MIN_EXTENSION_VERSION`].
    OutdatedExtension,
}

impl CaptureRejection {
    /// Stable identifier for the client, independent of UI language.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::MissingToken => "missing_token",
            Self::InvalidToken => "invalid_token",
            Self::OutdatedExtension => "outdated_extension",
            Self::TooLarge => "too_large",
            Self::UnsupportedType => "unsupported_type",
            Self::UnsupportedContent => "unsupported_content",
            Self::ForbiddenUrl(_) => "forbidden_url",
            Self::BadDestination(_) => "bad_destination",
        }
    }

    /// Human-readable reason, suitable for a toast.
    pub fn message(&self) -> String {
        match self {
            Self::MissingToken => "A pairing token is required".to_string(),
            Self::InvalidToken => {
                "The pairing token is wrong or was revoked; pair the extension again".to_string()
            }
            Self::OutdatedExtension => format!(
                "This extension is older than {MIN_EXTENSION_VERSION}; update it from Settings → Capture"
            ),
            Self::TooLarge => format!(
                "The capture is larger than {} MiB",
                MAX_BODY_BYTES / (1024 * 1024)
            ),
            Self::UnsupportedType => "Only images and videos can be captured".to_string(),
            Self::UnsupportedContent => {
                "The bytes are not an image or video container Omera can index".to_string()
            }
            Self::ForbiddenUrl(reason) => format!("The URL was refused: {reason}"),
            Self::BadDestination(reason) => format!("The destination was refused: {reason}"),
        }
    }
}

/// Whether `Content-Length` alone already exceeds the cap.
///
/// Checked before the body is read; the read itself is capped separately so a
/// lying or absent header cannot cause a large buffer.
pub fn declared_length_within_cap(content_length: Option<u64>) -> bool {
    content_length.is_none_or(|length| length <= MAX_BODY_BYTES)
}

/// Whether a declared content type is one the endpoint will consider.
///
/// This is a cheap pre-filter only; the bytes are sniffed afterwards and the
/// declared value is never trusted for the stored file.
pub fn acceptable_content_type(content_type: Option<&str>) -> bool {
    let Some(value) = content_type else {
        return false;
    };
    let mime = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    mime.starts_with("image/") || mime.starts_with("video/") || mime == "application/octet-stream"
}

/// Whether the sniffed container agrees with the declared content type.
///
/// A mismatch is a rejection (issue #462): a file claiming to be a PNG must
/// actually carry PNG magic bytes.
pub fn declared_type_matches(
    content_type: Option<&str>,
    container: omera_domain::Container,
) -> bool {
    let Some(value) = content_type else {
        return false;
    };
    let mime = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if mime == "application/octet-stream" {
        return true;
    }
    let expected = match container {
        omera_domain::Container::Png => "image/png",
        omera_domain::Container::Jpeg => "image/jpeg",
        omera_domain::Container::WebP => "image/webp",
        omera_domain::Container::Avif => "image/avif",
        omera_domain::Container::Mp4 => "video/mp4",
        omera_domain::Container::Webm => "video/webm",
        omera_domain::Container::Txt | omera_domain::Container::GitLfs => return false,
    };
    // Browsers also send `image/jpg` and `image/x-png`; accept those aliases.
    match mime.as_str() {
        "image/jpg" | "image/pjpeg" => expected == "image/jpeg",
        "image/x-png" => expected == "image/png",
        other => other == expected,
    }
}

/// Parse a semver-ish `major.minor.patch` into comparable numbers.
pub fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let trimmed = value.trim().trim_start_matches('v');
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts
        .next()
        .unwrap_or("0")
        .split(|ch: char| !ch.is_ascii_digit())
        .next()
        .unwrap_or("0")
        .parse()
        .ok()?;
    Some((major, minor, patch))
}

/// Whether a reported extension version is still supported.
pub fn extension_supported(reported: Option<&str>) -> bool {
    let Some(version) = reported.and_then(parse_version) else {
        // An extension that reports nothing predates the handshake; treat it as
        // outdated rather than accepting it silently.
        return false;
    };
    let minimum = parse_version(MIN_EXTENSION_VERSION).unwrap_or((0, 0, 0));
    version >= minimum
}

/// Constant-time byte comparison for pairing tokens.
///
/// Length is compared first, which is acceptable because the token length is
/// fixed and public; the contents are compared without an early exit.
pub fn tokens_equal(expected: &str, provided: &str) -> bool {
    let expected = expected.as_bytes();
    let provided = provided.as_bytes();
    if expected.len() != provided.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in expected.iter().zip(provided) {
        difference |= left ^ right;
    }
    difference == 0
}

/// Whether an IP address is one the URL fetch must never contact.
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_forbidden_v4(ip),
        IpAddr::V6(ip) => is_forbidden_v6(ip),
    }
}

fn is_forbidden_v4(ip: Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Carrier-grade NAT (100.64.0.0/10) is not a unicast public address.
        || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
        // 0.0.0.0/8 "this network" and 198.18.0.0/15 benchmarking.
        || ip.octets()[0] == 0
        || (ip.octets()[0] == 198 && (ip.octets()[1] == 18 || ip.octets()[1] == 19))
        // 192.0.0.0/24 IETF protocol assignments.
        || (ip.octets()[0] == 192 && ip.octets()[1] == 0 && ip.octets()[2] == 0)
}

fn is_forbidden_v6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return true;
    }
    let segments = ip.segments();
    // fc00::/7 unique local.
    if segments[0] & 0xfe00 == 0xfc00 {
        return true;
    }
    // fe80::/10 link local.
    if segments[0] & 0xffc0 == 0xfe80 {
        return true;
    }
    // IPv4-mapped (::ffff:0:0/96): judge by the embedded IPv4 address.
    if let Some(ipv4) = ip.to_ipv4_mapped() {
        return is_forbidden_v4(ipv4);
    }
    // 2001:db8::/32 documentation.
    segments[0] == 0x2001 && segments[1] == 0x0db8
}

/// Validate a capture URL before any request is made.
///
/// The host is resolved and every address checked, so a hostname that points
/// into a private range is refused even though the literal URL looks public.
pub fn validate_capture_url(raw: &str) -> Result<url::Url, CaptureRejection> {
    if raw.len() > 4096 {
        return Err(CaptureRejection::ForbiddenUrl("the URL is too long"));
    }
    let url = url::Url::parse(raw.trim())
        .map_err(|_| CaptureRejection::ForbiddenUrl("the URL is not valid"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(CaptureRejection::ForbiddenUrl(
            "only http and https URLs are allowed",
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(CaptureRejection::ForbiddenUrl(
            "URLs with credentials are not allowed",
        ));
    }
    let host = url
        .host_str()
        .ok_or(CaptureRejection::ForbiddenUrl("the URL has no host"))?;
    let port = url.port_or_known_default().unwrap_or(80);
    // `host_str` keeps brackets around IPv6 literals; strip them for parsing.
    let literal = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = literal.parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            return Err(CaptureRejection::ForbiddenUrl(
                "the URL points at a local or private address",
            ));
        }
        return Ok(url);
    }
    let resolved: Vec<IpAddr> = (literal, port)
        .to_socket_addrs()
        .map_err(|_| CaptureRejection::ForbiddenUrl("the host could not be resolved"))?
        .map(|socket| socket.ip())
        .collect();
    if resolved.is_empty() {
        return Err(CaptureRejection::ForbiddenUrl(
            "the host could not be resolved",
        ));
    }
    if resolved.iter().any(|ip| is_forbidden_ip(*ip)) {
        return Err(CaptureRejection::ForbiddenUrl(
            "the host resolves to a local or private address",
        ));
    }
    Ok(url)
}

/// Read timeout for a capture URL fetch.
///
/// Kept short: a capture is an interactive action, and the endpoint must not
/// hold a request open for a slow remote host.
pub const URL_FETCH_TIMEOUT: Duration = Duration::from_secs(20);

#[cfg(test)]
mod tests {
    use super::*;
    use omera_domain::Container;

    #[test]
    fn body_cap_applies_to_the_declared_length() {
        assert!(declared_length_within_cap(None));
        assert!(declared_length_within_cap(Some(MAX_BODY_BYTES)));
        assert!(!declared_length_within_cap(Some(MAX_BODY_BYTES + 1)));
    }

    #[test]
    fn only_image_video_and_octet_stream_types_pass_the_prefilter() {
        assert!(acceptable_content_type(Some("image/png")));
        assert!(acceptable_content_type(Some("image/jpeg; q=1")));
        assert!(acceptable_content_type(Some("video/webm")));
        assert!(acceptable_content_type(Some("application/octet-stream")));
        assert!(!acceptable_content_type(Some("text/html")));
        assert!(!acceptable_content_type(Some("application/json")));
        assert!(!acceptable_content_type(None));
    }

    #[test]
    fn declared_type_must_agree_with_the_magic_bytes() {
        assert!(declared_type_matches(Some("image/png"), Container::Png));
        assert!(declared_type_matches(Some("image/jpg"), Container::Jpeg));
        assert!(declared_type_matches(Some("image/x-png"), Container::Png));
        assert!(declared_type_matches(
            Some("application/octet-stream"),
            Container::WebP
        ));
        assert!(!declared_type_matches(Some("image/png"), Container::Jpeg));
        assert!(!declared_type_matches(Some("text/plain"), Container::Png));
        assert!(!declared_type_matches(None, Container::Png));
    }

    #[test]
    fn versions_are_compared_numerically_and_missing_ones_are_outdated() {
        assert_eq!(parse_version("0.9.0"), Some((0, 9, 0)));
        assert_eq!(parse_version("v1.2.3-beta"), Some((1, 2, 3)));
        assert!(extension_supported(Some("0.9.0")));
        assert!(extension_supported(Some("1.0.0")));
        assert!(!extension_supported(Some("0.8.9")));
        assert!(!extension_supported(Some("garbage")));
        assert!(!extension_supported(None));
    }

    #[test]
    fn tokens_are_compared_in_constant_time() {
        assert!(tokens_equal("abc123", "abc123"));
        assert!(!tokens_equal("abc123", "abc124"));
        assert!(!tokens_equal("abc123", "abc12"));
        assert!(!tokens_equal("abc123", ""));
    }

    #[test]
    fn loopback_link_local_private_and_multicast_targets_are_forbidden() {
        for raw in [
            "http://127.0.0.1/x.png",
            "http://localhost/x.png",
            "http://[::1]/x.png",
            "http://169.254.169.254/latest/meta-data",
            "http://10.0.0.5/x.png",
            "http://192.168.1.10/x.png",
            "http://172.16.3.4/x.png",
            "http://100.64.0.1/x.png",
            "http://0.0.0.0/x.png",
            "http://[fe80::1]/x.png",
            "http://[fd00::1]/x.png",
            "http://[::ffff:127.0.0.1]/x.png",
            "http://224.0.0.1/x.png",
        ] {
            assert!(
                matches!(
                    validate_capture_url(raw),
                    Err(CaptureRejection::ForbiddenUrl(_))
                ),
                "{raw} should be refused"
            );
        }
    }

    #[test]
    fn non_http_schemes_and_credentials_are_forbidden() {
        assert!(validate_capture_url("file:///etc/passwd").is_err());
        assert!(validate_capture_url("ftp://example.com/a.png").is_err());
        assert!(validate_capture_url("https://user:pass@example.com/a.png").is_err());
        assert!(validate_capture_url("not a url").is_err());
    }

    #[test]
    fn a_public_literal_address_is_allowed_without_a_dns_lookup() {
        let url = validate_capture_url("https://93.184.216.34/a.png").unwrap();
        assert_eq!(url.scheme(), "https");
    }

    #[test]
    fn rejection_codes_are_stable_and_messages_mention_the_cause() {
        assert_eq!(CaptureRejection::MissingToken.code(), "missing_token");
        assert_eq!(CaptureRejection::TooLarge.code(), "too_large");
        assert!(CaptureRejection::TooLarge.message().contains("64 MiB"));
        assert!(CaptureRejection::OutdatedExtension
            .message()
            .contains(MIN_EXTENSION_VERSION));
    }

    #[test]
    fn forbidden_ranges_are_checked_by_value_not_by_name() {
        assert!(is_forbidden_ip("127.0.0.1".parse().unwrap()));
        assert!(is_forbidden_ip("::1".parse().unwrap()));
        assert!(!is_forbidden_ip("93.184.216.34".parse().unwrap()));
        assert!(!is_forbidden_ip("2606:4700:4700::1111".parse().unwrap()));
    }
}
