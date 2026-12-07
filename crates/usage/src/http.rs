//! The HTTPS calls the account-based sources make, behind a trait so tests answer them from fixtures. HTTPS only, no
//! redirects, a 10 second timeout, and a body cap. A token only ever goes into a header, never into a log or an error.

use std::time::Duration;

use notchbase_net::Mode;
use ureq::http::HeaderMap;

use crate::remote::Fetched;

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_BODY: u64 = 256 * 1024;
const DEFAULT_RATE_HOLD: Duration = Duration::from_secs(5 * 60);

pub(crate) enum Body {
    None,
    Json(String),
}

pub(crate) struct Request<'a> {
    pub(crate) url: &'a str,
    pub(crate) headers: Vec<(&'static str, String)>,
    pub(crate) body: Body,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) body: String,
    pub(crate) retry_after: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetError {
    Offline,
    Timeout,
    Other,
}

pub(crate) trait Transport: Send {
    fn send(&self, request: &Request<'_>) -> Result<Reply, NetError>;
}

pub(crate) struct Live;

impl Transport for Live {
    fn send(&self, request: &Request<'_>) -> Result<Reply, NetError> {
        let agent = notchbase_net::agent(TIMEOUT, notchbase_net::user_agent!(), Mode::Exact);
        let result = match &request.body {
            Body::None => {
                let mut call = agent.get(request.url);
                for (name, value) in &request.headers {
                    call = call.header(*name, value);
                }
                call.call()
            }
            Body::Json(text) => {
                let mut call = agent.post(request.url);
                for (name, value) in &request.headers {
                    call = call.header(*name, value);
                }
                call.header("Content-Type", "application/json").send(text.as_str())
            }
        };
        let mut response = result.map_err(|err| match err {
            ureq::Error::Timeout(_) => NetError::Timeout,
            ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => NetError::Offline,
            _ => NetError::Other,
        })?;
        let status = response.status().as_u16();
        let retry_after = retry_after(response.headers());
        let body = if status == 200 {
            response.body_mut().with_config().limit(MAX_BODY).read_to_string().map_err(|_| NetError::Other)?
        } else {
            String::new()
        };
        Ok(Reply { status, body, retry_after })
    }
}

pub(crate) fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds = headers.get("retry-after")?.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(seconds))
}

/// What a non-200 reply means for `who`'s row. 401 is the only status that asks for a new login.
pub(crate) fn refused(reply: &Reply, who: &str) -> Fetched {
    match reply.status {
        401 => Fetched::Expired,
        403 => Fetched::failed(format!("This login can't read {who} usage")),
        429 => Fetched::Failed {
            message: "Rate limited, try again later".to_owned(),
            retry_after: Some(reply.retry_after.unwrap_or(DEFAULT_RATE_HOLD)),
        },
        status @ 500.. => {
            Fetched::Failed { message: format!("{who} is unavailable (HTTP {status})"), retry_after: reply.retry_after }
        }
        status => Fetched::failed(format!("Unexpected response (HTTP {status})")),
    }
}

pub(crate) fn unreachable(err: NetError, who: &str) -> Fetched {
    Fetched::failed(match err {
        NetError::Timeout => "Request timed out".to_owned(),
        NetError::Offline => format!("Can't reach {who}"),
        NetError::Other => "Couldn't load usage".to_owned(),
    })
}

#[cfg(test)]
pub(crate) mod script {
    //! A transport that answers from a list and remembers what it was asked.

    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::lock;

    /// The url, headers and body of one request.
    type Seen = (String, Vec<(&'static str, String)>, String);

    #[derive(Clone, Default)]
    pub(crate) struct Script {
        replies: Arc<Mutex<Vec<Result<Reply, NetError>>>>,
        pub(crate) seen: Arc<Mutex<Vec<Seen>>>,
    }

    impl Script {
        pub(crate) fn of(replies: Vec<Result<Reply, NetError>>) -> Self {
            Self { replies: Arc::new(Mutex::new(replies.into_iter().rev().collect())), ..Self::default() }
        }

        pub(crate) fn urls(&self) -> Vec<String> {
            lock(&self.seen).iter().map(|(url, ..)| url.clone()).collect()
        }
    }

    pub(crate) fn ok(body: &str) -> Result<Reply, NetError> {
        Ok(Reply { status: 200, body: body.to_owned(), retry_after: None })
    }

    pub(crate) fn status(status: u16, retry_after: Option<u64>) -> Result<Reply, NetError> {
        Ok(Reply { status, body: String::new(), retry_after: retry_after.map(Duration::from_secs) })
    }

    impl Transport for Script {
        fn send(&self, request: &Request<'_>) -> Result<Reply, NetError> {
            let body = match &request.body {
                Body::None => String::new(),
                Body::Json(text) => text.clone(),
            };
            lock(&self.seen).push((request.url.to_owned(), request.headers.clone(), body));
            lock(&self.replies).pop().unwrap_or(Err(NetError::Other))
        }
    }
}

#[cfg(test)]
mod tests {
    use ureq::http::HeaderValue;

    use super::*;

    fn reply(status: u16, retry_after: Option<u64>) -> Reply {
        Reply { status, body: String::new(), retry_after: retry_after.map(Duration::from_secs) }
    }

    #[test]
    fn statuses_become_outcomes() {
        assert!(matches!(refused(&reply(401, None), "Gemini"), Fetched::Expired));
        let Fetched::Failed { message, retry_after } = refused(&reply(403, None), "Gemini") else { panic!() };
        assert_eq!((message.as_str(), retry_after), ("This login can't read Gemini usage", None));
        let Fetched::Failed { retry_after, .. } = refused(&reply(429, Some(90)), "Gemini") else { panic!() };
        assert_eq!(retry_after, Some(Duration::from_secs(90)));
        let Fetched::Failed { retry_after, .. } = refused(&reply(429, None), "Gemini") else { panic!() };
        assert_eq!(retry_after, Some(DEFAULT_RATE_HOLD), "a rate limit always holds off");
        let Fetched::Failed { message, .. } = refused(&reply(503, None), "Gemini") else { panic!() };
        assert_eq!(message, "Gemini is unavailable (HTTP 503)");
        let Fetched::Failed { message, .. } = refused(&reply(302, None), "Gemini") else { panic!() };
        assert_eq!(message, "Unexpected response (HTTP 302)");
    }

    #[test]
    fn network_errors_read_plainly() {
        let message = |err| match unreachable(err, "Google") {
            Fetched::Failed { message, .. } => message,
            _ => panic!(),
        };
        assert_eq!(message(NetError::Offline), "Can't reach Google");
        assert_eq!(message(NetError::Timeout), "Request timed out");
        assert_eq!(message(NetError::Other), "Couldn't load usage");
    }

    #[test]
    fn retry_after_takes_whole_seconds() {
        let mut headers = HeaderMap::new();
        headers.insert("retry-after", HeaderValue::from_static(" 90 "));
        assert_eq!(retry_after(&headers), Some(Duration::from_secs(90)));
        assert_eq!(retry_after(&HeaderMap::new()), None);
    }
}
