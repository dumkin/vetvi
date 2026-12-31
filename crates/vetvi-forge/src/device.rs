//! Browser sign-in for a registered public client. A project, a Git remote
//! and a provider response cannot supply the destination of an OAuth POST.
use crate::{Provider, Token, client::https_client};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{blocking::Client, header};
use serde::Deserialize;
use std::{
    io::Read,
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};

const INVALID: &str = "The host could not start device sign-in. Use the CLI or a token.";
const EXPIRED: &str = "The sign-in code expired. Start again to get a new code.";
const MAX_RESPONSE: u64 = 32 * 1024;

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    error: String,
    #[serde(default)]
    device_code: String,
    #[serde(default)]
    user_code: String,
    #[serde(default)]
    verification_uri: String,
    #[serde(default)]
    interval: u64,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
}
impl Drop for Reply {
    fn drop(&mut self) {
        self.device_code.zeroize();
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}

fn post(client: &Client, url: &'static str, fields: &[(&str, &str)]) -> Result<Reply> {
    let response = client
        .post(url)
        .header(header::ACCEPT, "application/json")
        .form(fields)
        .send()
        .ok()
        .context("Could not reach the sign-in service. Try again.")?;
    let status = response.status();
    ensure!(status.is_success() || status.as_u16() == 400, INVALID);
    let mut body = Zeroizing::new(Vec::new());
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut body)
        .ok()
        .context(INVALID)?;
    ensure!(body.len() <= MAX_RESPONSE as usize, INVALID);
    let reply: Reply = serde_json::from_slice(&body).ok().context(INVALID)?;
    ensure!(status.is_success() || !reply.error.is_empty(), INVALID);
    Ok(reply)
}

struct Endpoints {
    start: &'static str,
    verify: &'static str,
    token: &'static str,
    scope: &'static str,
}

fn endpoints(provider: Provider) -> Endpoints {
    match provider {
        Provider::GitHub => Endpoints {
            start: "https://github.com/login/device/code",
            verify: "https://github.com/login/device",
            token: "https://github.com/login/oauth/access_token",
            scope: "repo",
        },
        Provider::GitLab => Endpoints {
            start: "https://gitlab.com/oauth/authorize_device",
            verify: "https://gitlab.com/oauth/device",
            token: "https://gitlab.com/oauth/token",
            scope: "api",
        },
    }
}

// No Debug, Serialize or Clone on pending authorizations.
pub struct DeviceLogin {
    provider: Provider,
    client_id: String,
    client: Client,
    code: Zeroizing<String>,
    user_code: String,
    expires: Instant,
    interval: Duration,
    next: Instant,
}

impl DeviceLogin {
    pub fn begin(provider: Provider, client_id: String) -> Result<Self> {
        ensure!(
            (1..=160).contains(&client_id.len())
                && client_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
            INVALID
        );
        let client = https_client()?;
        let links = endpoints(provider);
        let start = Instant::now();
        let reply = post(
            &client,
            links.start,
            &[("client_id", &client_id), ("scope", links.scope)],
        )?;
        Self::from_reply(provider, client_id, client, reply, start)
    }
    fn from_reply(
        provider: Provider,
        client_id: String,
        client: Client,
        mut reply: Reply,
        start: Instant,
    ) -> Result<Self> {
        ensure!(
            reply.error.is_empty()
                && reply.verification_uri == endpoints(provider).verify
                && (4..=32).contains(&reply.user_code.len())
                && reply
                    .user_code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && (8..=2048).contains(&reply.device_code.len())
                && reply.device_code.bytes().all(|b| b.is_ascii_graphic())
                && (1..=3600).contains(&reply.expires_in)
                && reply.interval <= reply.expires_in,
            INVALID
        );
        let interval = Duration::from_secs(if reply.interval == 0 {
            5
        } else {
            reply.interval
        });
        Ok(Self {
            provider,
            client_id,
            client,
            code: Zeroizing::new(std::mem::take(&mut reply.device_code)),
            user_code: std::mem::take(&mut reply.user_code),
            expires: start + Duration::from_secs(reply.expires_in),
            interval,
            next: Instant::now() + interval,
        })
    }
    pub fn browser_url(&self) -> &'static str {
        endpoints(self.provider).verify
    }
    pub fn user_code(&self) -> &str {
        &self.user_code
    }
    pub fn wait(&self) -> Duration {
        self.next
            .min(self.expires)
            .saturating_duration_since(Instant::now())
    }

    pub fn poll(&mut self) -> Result<Option<Token>> {
        let now = Instant::now();
        ensure!(now < self.expires, EXPIRED);
        if now < self.next {
            return Ok(None);
        }
        let reply = post(
            &self.client,
            endpoints(self.provider).token,
            &[
                ("client_id", &self.client_id),
                ("device_code", &self.code),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
        )?;
        self.receive(reply, Instant::now())
    }
    fn receive(&mut self, mut reply: Reply, now: Instant) -> Result<Option<Token>> {
        ensure!(now < self.expires, EXPIRED);
        match reply.error.as_str() {
            "authorization_pending" => {}
            "slow_down" => {
                self.interval = (self.interval + Duration::from_secs(5))
                    .max(Duration::from_secs(reply.interval.min(3600)));
            }
            "access_denied" => bail!("Sign-in canceled. Your accounts are unchanged."),
            "expired_token" => bail!(EXPIRED),
            "" if !reply.access_token.is_empty() => {
                return Token::new(std::mem::take(&mut reply.access_token).into_bytes()).map(Some);
            }
            _ => bail!(INVALID),
        }
        self.next = now + self.interval;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(provider: Provider) -> Reply {
        serde_json::from_value(serde_json::json!({"device_code":"synthetic-code","user_code":"1234-5678","verification_uri":endpoints(provider).verify,"expires_in":60,"interval":5})).unwrap()
    }
    #[test]
    fn endpoint_binding_and_untrusted_host_text() -> Result<()> {
        for provider in [Provider::GitLab, Provider::GitHub] {
            let mut data = reply(provider);
            data.verification_uri
                .push_str(".invalid/?code=synthetic-code");
            let error = DeviceLogin::from_reply(
                provider,
                "vetvi".into(),
                https_client()?,
                data,
                Instant::now(),
            )
            .err()
            .unwrap();
            assert!(!error.to_string().contains("synthetic"));
        }
        Ok(())
    }
    #[test]
    fn respects_polling_backoff_expiry_and_denial_without_echoing_secrets() -> Result<()> {
        for provider in [Provider::GitLab, Provider::GitHub] {
            let now = Instant::now();
            let mut flow = DeviceLogin::from_reply(
                provider,
                "vetvi".into(),
                https_client()?,
                reply(provider),
                now,
            )?;
            assert_eq!(flow.user_code(), "1234-5678");
            for code in ["authorization_pending", "slow_down", "slow_down"] {
                let mut r = reply(provider);
                r.error = code.into();
                assert!(flow.receive(r, now)?.is_none());
            }
            assert_eq!(flow.next, now + Duration::from_secs(15));
            for error in [
                "expired_token",
                "access_denied",
                "server error with synthetic-code",
            ] {
                let mut r = reply(provider);
                r.error = error.into();
                let message = flow.receive(r, now).err().unwrap().to_string();
                assert!(!message.contains("synthetic"));
            }
            let mut ok = reply(provider);
            ok.access_token = "sample-token".into();
            assert_eq!(
                flow.receive(ok, now)?.unwrap().credential(),
                b"sample-token"
            );
            flow.expires = now;
            assert!(flow.poll().is_err());
        }
        Ok(())
    }
}
