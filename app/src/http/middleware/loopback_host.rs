use laravel::http::{Next, Request, Response, middleware};

const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];

/// Answers only requests addressed to this machine by a loopback name. A web page that rebinds its
/// own domain to 127.0.0.1 still sends that domain as `Host`, and the framework's `TrustHosts`
/// checks nothing in the `local` environment.
#[middleware]
pub async fn ensure_loopback_host(request: Request, next: Next) -> laravel::Result<Response> {
    laravel::abort_unless(is_loopback_host(request.header("host")), 400)?;

    Ok(next.run(request).await)
}

fn is_loopback_host(host: Option<&str>) -> bool {
    host.is_some_and(|host| {
        LOOPBACK_HOSTS.iter().any(|name| {
            host.split_at_checked(name.len())
                .is_some_and(|(start, rest)| start.eq_ignore_ascii_case(name) && is_port_suffix(rest))
        })
    })
}

fn is_port_suffix(suffix: &str) -> bool {
    suffix.is_empty()
        || suffix
            .strip_prefix(':')
            .is_some_and(|port| port.bytes().all(|byte| byte.is_ascii_digit()) && port.parse::<u16>().is_ok())
}

#[cfg(test)]
mod tests {
    use super::is_loopback_host;

    #[test]
    fn loopback_names_are_accepted_with_or_without_a_port() {
        for host in [
            "127.0.0.1",
            "127.0.0.1:8000",
            "localhost",
            "LocalHost:8000",
            "[::1]",
            "[::1]:8000",
        ] {
            assert!(is_loopback_host(Some(host)), "{host}");
        }
    }

    #[test]
    fn every_other_host_is_rejected() {
        for host in [
            "",
            "evil.example",
            "evil.example:8000",
            "127.0.0.1.evil.example",
            "localhost.evil.com",
            "localhost.",
            "evillocalhost",
            "127.0.0.10",
            "127.0.0.1@evil.example",
            "127.0.0.1:8000@evil.example",
            "127.0.0.1:",
            "127.0.0.1:+80",
            "127.0.0.1:65536",
            "::1",
            "0.0.0.0:8000",
        ] {
            assert!(!is_loopback_host(Some(host)), "{host}");
        }
    }

    #[test]
    fn a_missing_host_is_rejected() {
        assert!(!is_loopback_host(None));
    }
}
