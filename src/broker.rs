// broker.rs

//! What the URL of an MQTT broker tells. Has no ESP dependencies, so that `./test_host` can test it.

/// The schemes of ESP-IDF's MQTT client, and whether they use TLS.
const SCHEMES: [(&str, bool); 4] = [("mqtt", false), ("mqtts", true), ("ws", false), ("wss", true)];

/// Whether the connection uses TLS, or `None` if the URL is not one of a broker.
pub fn tls(url: &str) -> Option<bool> {
    let (scheme, _) = url.split_once("://")?;
    let known = SCHEMES.iter().find(|(name, _)| name.eq_ignore_ascii_case(scheme))?;
    (!host(url).is_empty()).then_some(known.1)
}

/// The host name or address, in lower case.
pub fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let server = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let server = server.rsplit_once('@').map_or(server, |(_, server)| server);
    let host = match server.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => server,
    };
    host.trim().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_tls_by_the_scheme() {
        assert_eq!(tls("mqtt://10.0.0.1:1883"), Some(false));
        assert_eq!(tls("mqtts://broker.example"), Some(true));
        assert_eq!(tls("WSS://broker.example/mqtt"), Some(true));
        for url in [
            "",
            "broker.example:1883",
            "http://broker.example",
            "mqtt://",
            "mqtts://:8883",
        ] {
            assert_eq!(tls(url), None, "{url}");
        }
    }

    #[test]
    fn finds_the_host() {
        for url in [
            "mqtt://Broker.example",
            "mqtts://broker.example:8883",
            "mqtt://user:p@ss@broker.example:1883/",
            "wss://broker.example/mqtt?a=b@c",
        ] {
            assert_eq!(host(url), "broker.example", "{url}");
        }
        assert_ne!(host("mqtt://broker.example"), host("mqtt://broker.example.org"));
    }
}
// EOF
