//! Microsoft Entra public-client sign-in for the desktop tenant browser.
//! Each account selection creates a new, in-memory token cache.

mod callback;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use oauth2::basic::{BasicClient, BasicErrorResponse, BasicTokenResponse, BasicTokenType};
use oauth2::{
    AuthType, AuthUrl, ClientId, CsrfToken, EndpointNotSet, EndpointSet, HttpRequest, HttpResponse,
    PkceCodeChallenge, RedirectUrl, RefreshToken, RequestTokenError, Scope, TokenResponse,
    TokenUrl,
};

use crate::auth::{Audience, Secret, TokenSource};
use crate::http::{Request, Transport, UreqTransport};
use crate::{Error, Result};

// Microsoft's Power BI Desktop public client, also used by Tabular Editor.
// https://learn.microsoft.com/en-us/power-platform/admin/apps-to-allow
const POWER_BI_DESKTOP_CLIENT_ID: &str = "7f67af8a-fedc-4b08-8b4e-37c4d127b6cf";
const AUTHORITY: &str = "https://login.microsoftonline.com/organizations/oauth2/v2.0";

type Client = BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

struct Account {
    client: Client,
    label: String,
    cache: Mutex<TokenCache>,
}

#[derive(Default)]
struct TokenCache {
    refresh: Option<RefreshToken>,
    access: HashMap<Audience, (Secret, Instant)>,
}

impl TokenCache {
    fn store(&mut self, audience: Audience, response: &BasicTokenResponse) -> Result<Secret> {
        let value = response.access_token().secret();
        if response.token_type() != &BasicTokenType::Bearer || value.is_empty() {
            return Err(Error::Auth(
                "Microsoft did not return a bearer token.".into(),
            ));
        }
        let token = Secret::new(value.as_str());
        // Renew before expiry. An absent lifetime means we have no basis for reuse.
        let reuse = response
            .expires_in()
            .unwrap_or_default()
            .saturating_sub(Duration::from_secs(60));
        if let Some(deadline) = Instant::now().checked_add(reuse) {
            self.access.insert(audience, (token.clone(), deadline));
        }
        if let Some(refresh) = response.refresh_token() {
            self.refresh = Some(refresh.clone());
        }
        Ok(token)
    }
}

/// A desktop account session. Its credentials are released with the last handle.
#[derive(Clone)]
pub struct Session(Arc<Account>);

impl Session {
    /// Opens the system browser to select a work or school account. Run on a worker thread.
    ///
    /// # Errors
    /// Returns an error when opening the browser, receiving the callback, or exchanging tokens fails,
    /// or when the user cancels or the browser sign-in times out.
    pub fn login(cancel: &AtomicBool) -> Result<Self> {
        Self::login_with(
            cancel,
            &UreqTransport::new(Duration::from_secs(30)),
            |url| {
                webbrowser::open(url).map_err(|_| {
                    Error::Auth("Could not open your browser for Microsoft sign-in.".into())
                })
            },
        )
    }

    fn login_with(
        cancel: &AtomicBool,
        transport: &dyn Transport,
        open_browser: impl FnOnce(&str) -> Result<()>,
    ) -> Result<Self> {
        check_cancel(cancel)?;
        let client = client()?;
        let callback = callback::Listener::bind()?;
        let redirect = RedirectUrl::new(callback.redirect_uri())
            .map_err(|_| Error::Auth("Invalid local sign-in address.".into()))?;
        let client = client.set_redirect_uri(redirect);
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state) = client
            .authorize_url(CsrfToken::new_random)
            .add_extra_param("prompt", "select_account")
            // MSAL's system-browser flow uses form_post. Entra can reject the query default.
            .add_extra_param("response_mode", "form_post")
            .add_scope(Scope::new(Audience::Fabric.scope()))
            .add_scope(Scope::new("offline_access".into()))
            .set_pkce_challenge(challenge)
            .url();
        check_cancel(cancel)?;
        open_browser(url.as_str())?;
        let code = callback.wait(&state, cancel)?;
        check_cancel(cancel)?;
        let response = client
            .exchange_code(code)
            .set_pkce_verifier(verifier)
            .request(&|request| send_token(transport, request))
            .map_err(token_error)?;
        check_cancel(cancel)?;
        let mut cache = TokenCache::default();
        let token = cache.store(Audience::Fabric, &response)?;
        Ok(Self(Arc::new(Account {
            client,
            label: account_label(&token).unwrap_or_else(|| "Microsoft account".into()),
            cache: Mutex::new(cache),
        })))
    }

    /// Display name or username for the signed-in account.
    #[must_use]
    pub fn account(&self) -> &str {
        &self.0.label
    }

    /// Whether both handles refer to the same account selection and tokens.
    #[must_use]
    pub fn same_session(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl TokenSource for Session {
    fn token(&self, audience: Audience, transport: &dyn Transport) -> Result<Secret> {
        // Serialize refreshes from concurrent browser and fetch workers so a rotated refresh
        // token is always used by the next exchange.
        let mut cache = self
            .0
            .cache
            .lock()
            .map_err(|_| Error::Auth("Please sign in again.".into()))?;
        if let Some((token, deadline)) = cache.access.get(&audience)
            && Instant::now() < *deadline
        {
            return Ok(token.clone());
        }
        let refresh = cache.refresh.as_ref().ok_or_else(|| {
            Error::Auth(
                "Microsoft did not grant offline access for this account. Sign in again.".into(),
            )
        })?;
        let response = self
            .0
            .client
            .exchange_refresh_token(refresh)
            .add_scope(Scope::new(audience.scope()))
            .request(&|request| send_token(transport, request))
            .map_err(token_error)?;
        cache.store(audience, &response)
    }

    fn manages_token_cache(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        "Microsoft account".into()
    }
}

fn client() -> Result<Client> {
    let invalid = |_| Error::Auth("Invalid Microsoft sign-in endpoint.".into());
    Ok(
        BasicClient::new(ClientId::new(POWER_BI_DESKTOP_CLIENT_ID.into()))
            .set_auth_uri(AuthUrl::new(format!("{AUTHORITY}/authorize")).map_err(invalid)?)
            .set_token_uri(TokenUrl::new(format!("{AUTHORITY}/token")).map_err(invalid)?)
            .set_auth_type(AuthType::RequestBody),
    )
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(Error::Auth("Microsoft sign-in was cancelled.".into()))
    } else {
        Ok(())
    }
}

// Use the service's redirect-disabled HTTP transport for each exchange.
fn send_token(transport: &dyn Transport, request: HttpRequest) -> Result<HttpResponse> {
    let (parts, bytes) = request.into_parts();
    let body = String::from_utf8(bytes)
        .map_err(|_| Error::Auth("Invalid Microsoft token request.".into()))?;
    let response = transport.send(&Request {
        method: "POST",
        url: parts.uri.to_string(),
        authorization: None,
        body: Some((body, "application/x-www-form-urlencoded")),
    })?;
    let mut reply = oauth2::http::Response::builder().status(response.status);
    if let Some(mime) = response.header("content-type") {
        reply = reply.header("content-type", mime);
    }
    reply
        .body(response.body)
        .map_err(|_| Error::Auth("Invalid Microsoft token response.".into()))
}

fn token_error(error: RequestTokenError<Error, BasicErrorResponse>) -> Error {
    match error {
        RequestTokenError::Request(source) => source,
        RequestTokenError::ServerResponse(response) => refused(
            response.error().as_ref(),
            response.error_description().map(String::as_str),
        ),
        _ => Error::Auth("Microsoft returned an unexpected token response.".into()),
    }
}

fn refused(error: &str, description: Option<&str>) -> Error {
    // Keep only Microsoft's numeric diagnostic code. Descriptions can include
    // account details; malformed responses can contain credential material.
    let code = description
        .and_then(|text| text.strip_prefix("AADSTS"))
        .and_then(|text| text.split_once(':'))
        .map(|(digits, _)| digits)
        .filter(|digits| {
            (4..=12).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
        });
    let explanation = match (error, code) {
        (_, Some("70007")) => "Microsoft rejected the browser response mode requested by ripbi.",
        ("access_denied", _) => "Access was denied or sign-in was cancelled.",
        ("invalid_client" | "unauthorized_client", _) => {
            "Microsoft rejected sign-in with the Power BI Desktop client."
        }
        ("consent_required" | "invalid_scope", _) => {
            "Check delegated permissions and consent for the application in your tenant."
        }
        ("interaction_required" | "invalid_grant" | "login_required", _) => {
            "Sign in again and check your tenant's consent settings."
        }
        _ => "Try signing in again. If it still fails, report the error code.",
    };
    let diagnostic = code.map_or_else(String::new, |digits| format!(" (AADSTS{digits})"));
    Error::Auth(format!(
        "Microsoft declined the request{diagnostic}. {explanation}"
    ))
}

// Token claims are display hints only. Microsoft may also return an opaque token.
fn account_label(token: &Secret) -> Option<String> {
    let payload = token.expose().split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    ["preferred_username", "upn", "unique_name", "name"]
        .iter()
        .filter_map(|claim| claims.get(claim)?.as_str())
        .find(|label| !label.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests;
