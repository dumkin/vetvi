//! All API calls stay on one host. Only the dedicated log reader may use
//! a validated storage redirect and never sends it an API credential.
mod trace;
use crate::{Project, Provider, Server};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Method, Url, blocking::Client, header, redirect::Policy};
use serde_json::Value;
use std::{fmt, io::Read, sync::Arc, time::Duration};
use zeroize::Zeroizing;

const MAX_JSON: u64 = 12 * 1024 * 1024;
const INVALID: &str = "The host returned an unexpected response. Refresh to try again.";

/// Never implement Debug, Display or Serialize for an access token.
pub struct Token(Zeroizing<Vec<u8>>);
impl Token {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        let bytes = Zeroizing::new(bytes);
        ensure!(
            (8..=2048).contains(&bytes.len()) && bytes.iter().all(u8::is_ascii_graphic),
            "Paste a single access token without spaces."
        );
        Ok(Self(bytes))
    }

    /// For writing to the platform credential store, not the profile database.
    pub fn credential(&self) -> &[u8] {
        &self.0
    }

    fn bearer(&self) -> Result<header::HeaderValue> {
        let mut value = Zeroizing::new(b"Bearer ".to_vec());
        value.extend_from_slice(&self.0);
        let mut header = header::HeaderValue::from_bytes(&value)
            .ok()
            .context("Invalid access token.")?;
        header.set_sensitive(true);
        Ok(header)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub id: u64,
    pub login: String,
    pub name: String,
}

impl User {
    fn parse(value: &Value) -> Result<Self> {
        let id = value["id"].as_u64().filter(|&n| n > 0).context(INVALID)?;
        let login = account_name(value).context(INVALID)?;
        let name = display(&value["name"], 100);
        Ok(Self { id, login, name })
    }
}

pub(crate) fn account_name(value: &Value) -> Option<String> {
    let login = value["login"]
        .as_str()
        .or_else(|| value["username"].as_str())?;
    (!login.is_empty()
        && login.len() <= 255
        && login
            .chars()
            .all(|c| c.is_alphanumeric() || "._-[]".contains(c)))
    .then(|| login.to_string())
}

pub(crate) fn display(value: &Value, limit: usize) -> String {
    clean(value.as_str().unwrap_or(""), limit)
}

pub(crate) fn clean(input: &str, limit: usize) -> String {
    let mut out = String::new();
    for (index, c) in input.chars().enumerate() {
        if index == limit {
            out.push('…');
            break;
        }
        if c == '\r' {
            continue;
        }
        out.push(match c {
            '\n' | '\t' => c,
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => '�',
            c if c.is_control() => '�',
            c => c,
        });
    }
    out
}

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub(crate) authenticated: bool,
    pub(crate) limited: bool,
    pub(crate) retry_after: Option<u64>,
}

impl ApiError {
    pub fn rate_limited(&self) -> bool {
        self.limited
    }

    #[cfg(feature = "test-support")]
    pub fn simulated(status: u16, limited: bool) -> Self {
        Self {
            status,
            authenticated: true,
            limited,
            retry_after: None,
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.limited {
            return match self.retry_after {
                Some(s) => write!(f, "Rate limit reached. Try again in {s} seconds."),
                None => write!(f, "Rate limit reached. Wait before refreshing."),
            };
        }
        let message = match self.status {
            400 => "The host rejected this action. Check the selected revision and fields.",
            401 if !self.authenticated => {
                "Connect an account in Settings → Integrations to view this content."
            }
            401 => "Sign in again in Settings → Integrations. The token is invalid or expired.",
            403 => {
                "Access denied. Check your account permissions, token access, and organization SSO."
            }
            404 => "Not found or private. Check this remote and the account's project access.",
            405 => "The host does not allow this action in the current state.",
            409 | 412 => "This revision changed. Refresh before continuing.",
            422 => {
                "The host rejected this change. Refresh and check permissions, pending reviews, or line positions."
            }
            500..=599 => "The host is temporarily unavailable. Check the result before retrying.",
            _ => "The host could not complete this request.",
        };
        write!(f, "{message} (HTTP {})", self.status)
    }
}

impl std::error::Error for ApiError {}

pub(crate) struct Reply {
    pub json: Value,
    pub next: bool,
}

pub(crate) trait Transport: Send + Sync {
    fn send(&self, method: Method, url: Url, body: Option<Value>) -> Result<Reply>;
    // Offline transports simulate text as a JSON string. HTTP streams a
    // separate, strictly bounded response through the same sanitizer.
    fn log(&self, url: Url, _github: bool) -> Result<String> {
        let reply = self.send(Method::GET, url, None)?;
        Ok(trace::excerpt(
            reply.json.as_str().context("Log unavailable.")?,
        ))
    }
}

struct Http {
    client: Client,
    auth: Option<header::HeaderValue>,
}

pub(crate) fn https_client() -> Result<Client> {
    Client::builder()
        .user_agent(concat!("Vetvi/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(22))
        .pool_idle_timeout(Duration::from_secs(60))
        .build()
        .ok()
        .context("Could not start the HTTPS client.")
}
impl Http {
    fn new(token: Option<&Token>) -> Result<Self> {
        Ok(Self {
            client: https_client()?,
            auth: token.map(Token::bearer).transpose()?,
        })
    }
}

fn has_next(headers: &header::HeaderMap) -> bool {
    // Never follow an absolute Link URL from a server. Request the next page
    // by number on the same endpoint with exactly the same scope.
    headers
        .get("x-next-page")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u32>().ok())
        .is_some_and(|v| v > 0)
        || headers
            .get_all(header::LINK)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|v| {
                v.split(',').any(|link| {
                    link.split(';')
                        .skip(1)
                        .any(|tag| matches!(tag.trim(), "rel=\"next\"" | "rel=next"))
                })
            })
}

impl Transport for Http {
    fn log(&self, url: Url, github: bool) -> Result<String> {
        self.read_job_log(url, github)
    }
    fn send(&self, method: Method, url: Url, body: Option<Value>) -> Result<Reply> {
        let mut request = self
            .client
            .request(method, url)
            .header(header::ACCEPT, "application/json");
        if let Some(auth) = &self.auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        if let Some(body) = body {
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        let response = request.send().map_err(|e| {
            let message = if e.is_timeout() {
                "The host did not respond in time. Refresh to check the result before retrying."
            } else if e.is_connect() {
                "Could not connect to the host. Check the network and TLS certificate."
            } else {
                "The connection was interrupted. Check the result before retrying."
            };
            anyhow::anyhow!(message)
        })?;
        let headers = response.headers();
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            if (300..400).contains(&status) {
                bail!("The host redirected the request. Check the project's new address.");
            }
            return Err(ApiError {
                status,
                authenticated: self.auth.is_some(),
                limited: status == 429
                    || status == 403
                        && headers
                            .get("x-ratelimit-remaining")
                            .is_some_and(|v| v == "0"),
                retry_after: headers
                    .get(header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok()?.parse().ok()),
            }
            .into());
        }
        let next = has_next(headers);
        ensure!(
            response.content_length().unwrap_or(0) <= MAX_JSON,
            "Response too large. Try a smaller review."
        );
        let mut bytes = Vec::new();
        response
            .take(MAX_JSON + 1)
            .read_to_end(&mut bytes)
            .ok()
            .context("The response ended early. Refresh to check the result.")?;
        ensure!(
            bytes.len() as u64 <= MAX_JSON,
            "Response too large. Try a smaller review."
        );
        let json = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).ok().context(INVALID)?
        };
        Ok(Reply { json, next })
    }
}

/// This object is immutable and reusable by concurrent background workers.
/// Its authenticated identity comes from the host, never from the remote URL.
#[derive(Clone)]
pub struct Session {
    pub(crate) server: Server,
    pub(crate) user: Option<User>,
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) journal: Option<Arc<dyn crate::DeliveryStore>>,
    pub(crate) acknowledgments: Option<crate::delivery::Acknowledgments>,
}

impl Session {
    pub fn anonymous(server: Server) -> Result<Self> {
        Ok(Self {
            server,
            user: None,
            transport: Arc::new(Http::new(None)?),
            journal: None,
            acknowledgments: None,
        })
    }

    pub fn connect(server: Server, token: &Token) -> Result<Self> {
        Self::authenticate(server, Arc::new(Http::new(Some(token))?))
    }

    fn authenticate(server: Server, transport: Arc<dyn Transport>) -> Result<Self> {
        let mut session = Self {
            server,
            user: None,
            transport,
            journal: None,
            acknowledgments: None,
        };
        let reply = session.get(&format!("{}/user", session.server.api()))?;
        session.user = Some(User::parse(&reply.json)?);
        Ok(session)
    }

    pub fn server(&self) -> &Server {
        &self.server
    }
    pub fn user(&self) -> Option<&User> {
        self.user.as_ref()
    }
    pub fn provider(&self) -> Provider {
        self.server.provider()
    }

    pub(crate) fn check(&self, project: &Project) -> Result<()> {
        ensure!(
            &self.server == project.server(),
            "This project belongs to another server."
        );
        Ok(())
    }

    pub(crate) fn get(&self, url: &str) -> Result<Reply> {
        self.request(Method::GET, url, None)
    }

    fn checked_url(&self, url: &str) -> Result<Url> {
        const UNSAFE: &str = "The request does not belong to this account's API.";
        let api = self.server.api();
        let parsed = Url::parse(url).ok().context(UNSAFE)?;
        ensure!(
            parsed.scheme() == "https"
                && parsed.username().is_empty()
                && parsed.password().is_none()
                && parsed.fragment().is_none()
                && (parsed.as_str().starts_with(&format!("{api}/"))
                    || parsed.as_str() == self.server.graphql()),
            UNSAFE
        );
        Ok(parsed)
    }
    pub(crate) fn job_log(&self, url: &str) -> Result<String> {
        self.transport
            .log(self.checked_url(url)?, self.provider() == Provider::GitHub)
    }

    pub(crate) fn request(&self, method: Method, url: &str, body: Option<Value>) -> Result<Reply> {
        let parsed = self.checked_url(url)?;
        ensure!(
            method == Method::GET || self.user.is_some(),
            "Connect an account in Settings → Integrations to continue."
        );
        self.transport.send(method, parsed, body)
    }
}

/// An in-memory transport for cross-crate UI tests. These sessions cannot
/// make HTTP requests or access credentials, even on an unhandled route.
#[cfg(feature = "test-support")]
impl Session {
    pub fn simulated<F>(server: Server, responder: F) -> Result<Self>
    where
        F: Fn(Method, Url, Option<Value>) -> Result<(Value, bool)> + Send + Sync + 'static,
    {
        struct Offline<F>(F);
        impl<F> Transport for Offline<F>
        where
            F: Fn(Method, Url, Option<Value>) -> Result<(Value, bool)> + Send + Sync,
        {
            fn send(&self, method: Method, url: Url, body: Option<Value>) -> Result<Reply> {
                let (json, next) = (self.0)(method, url, body)?;
                Ok(Reply { json, next })
            }
        }
        Self::authenticate(server, Arc::new(Offline(responder)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Identity;
    impl Transport for Identity {
        fn send(&self, method: Method, url: Url, body: Option<Value>) -> Result<Reply> {
            assert_eq!(method, Method::GET);
            assert!(matches!(
                url.as_str(),
                "https://api.github.com/user" | "https://gitlab.com/api/v4/user"
            ));
            assert!(body.is_none());
            Ok(Reply {
                json: json!({"id":42,"username":"ada","name":"Ada"}),
                next: false,
            })
        }
    }

    #[test]
    fn rejects_foreign_urls_and_anonymous_posts_before_network_access() {
        for provider in [Provider::GitLab, Provider::GitHub] {
            let mut session = Session::authenticate(provider.cloud(), Arc::new(Identity)).unwrap();
            assert_eq!(session.user().unwrap().id, 42);
            for url in [
                "https://api.github.com.fake/anything",
                "https://api.github.com@other.com/",
                "https://gitlab.com/api/v4/../../foo",
                "http://api.github.com/user",
                "https://other.net/?token=secret",
            ] {
                let error = session.get(url).err().unwrap().to_string();
                assert!(!error.contains("secret"));
            }
            session.user = None;
            assert!(
                session
                    .request(
                        Method::POST,
                        &format!("{}/user", session.server.api()),
                        None
                    )
                    .is_err()
            );
        }
    }

    #[test]
    fn token_headers_are_sensitive_and_unsafe_tokens_are_not_printed() {
        let token = Token::new(b"test-only-token".to_vec()).ok().unwrap();
        assert!(token.bearer().unwrap().is_sensitive());
        assert!(!format!("{:?}", token.bearer().unwrap()).contains("test-only-token"));
        let failure = Token::new(b"private\r\nheader".to_vec()).err().unwrap();
        assert!(!failure.to_string().contains("private"));
        let mut headers = header::HeaderMap::new();
        headers.insert(
            header::LINK,
            "<https://other.invalid>; rel=\"next\"".parse().unwrap(),
        );
        assert!(has_next(&headers));
        headers.clear();
        headers.insert("x-next-page", "2".parse().unwrap());
        assert!(has_next(&headers));
        assert!(User::parse(&json!({"id":1,"login":"user\nname"})).is_err());
    }
}
