use std::cell::RefCell;
use std::io::Write;
use std::net::{Ipv4Addr, TcpStream};
use std::rc::Rc;

use oauth2::PkceCodeVerifier;
use oauth2::url::{Url, form_urlencoded};
use serde_json::json;

use super::*;
use crate::Service;
use crate::http::Response;

const CLIENT: &str = "7f67af8a-fedc-4b08-8b4e-37c4d127b6cf";

#[derive(Default)]
struct TokenEndpoint {
    requests: RefCell<Vec<Request>>,
}

impl Transport for Rc<TokenEndpoint> {
    fn send(&self, request: &Request) -> Result<Response> {
        let mut requests = self.requests.borrow_mut();
        requests.push(request.clone());
        let response = match requests.len() {
            1 => {
                let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .encode(br#"{"upn":"reader@example.invalid"}"#);
                json!({"access_token": format!("header.{claims}.sig"), "refresh_token":"refresh-one", "token_type":"Bearer", "expires_in":3600})
            }
            2 => {
                json!({"access_token":"power-bi", "refresh_token":"refresh-two", "token_type":"Bearer", "expires_in":3600})
            }
            _ => json!({"access_token":"renewed-fabric", "token_type":"Bearer", "expires_in":3600}),
        };
        Ok(Response {
            status: 200,
            body: serde_json::to_vec(&response).unwrap(),
            ..Response::default()
        })
    }
}

fn fields(form: &str) -> HashMap<String, String> {
    form_urlencoded::parse(form.as_bytes())
        .into_owned()
        .collect()
}

#[test]
fn power_bi_desktop_client_redeems_pkce_and_refreshes_for_each_audience() {
    let transport = Rc::new(TokenEndpoint::default());
    let mut challenge = String::new();
    let mut redirect = String::new();
    let session = Session::login_with(&AtomicBool::new(false), &transport, |raw| {
        let url = Url::parse(raw).unwrap();
        assert_eq!(url.host_str(), Some("login.microsoftonline.com"));
        assert_eq!(url.path(), "/organizations/oauth2/v2.0/authorize");
        let query = fields(url.query().unwrap());
        assert_eq!(query["client_id"], CLIENT);
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["response_mode"], "form_post");
        assert_eq!(query["prompt"], "select_account");
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(
            query["scope"],
            format!("{} offline_access", Audience::Fabric.scope())
        );
        challenge = query["code_challenge"].clone();
        redirect = query["redirect_uri"].clone();
        let callback = Url::parse(&redirect).unwrap();
        assert_eq!(callback.host_str(), Some("localhost"));
        assert_eq!(callback.path(), "/");
        let port = callback.port().unwrap();
        for state in ["foreign-state", &query["state"]] {
            let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            let body = format!("code=sample%2Bcode&state={state}");
            write!(
                socket,
                "POST / HTTP/1.1\r\nHost: localhost:{port}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(session.account(), "reader@example.invalid");
    assert!(session.same_session(&session.clone()));
    assert_eq!(transport.requests.borrow().len(), 1);
    let service = Service::new(Box::new(Rc::clone(&transport)), Box::new(session.clone()));
    let initial = service.token(Audience::Fabric).unwrap();
    assert_eq!(
        account_label(&initial).as_deref(),
        Some("reader@example.invalid")
    );
    assert_eq!(
        service.token(Audience::PowerBi).unwrap().expose(),
        "power-bi"
    );
    assert_eq!(
        service.token(Audience::PowerBi).unwrap().expose(),
        "power-bi"
    );
    // Simulate expiration during a single long-running fetch.
    session
        .0
        .cache
        .lock()
        .unwrap()
        .access
        .get_mut(&Audience::Fabric)
        .unwrap()
        .1 = Instant::now();
    assert_eq!(
        service.token(Audience::Fabric).unwrap().expose(),
        "renewed-fabric"
    );
    let requests = transport.requests.borrow();
    assert_eq!(requests.len(), 3);
    let forms: Vec<_> = requests
        .iter()
        .map(|request| {
            assert_eq!(
                request.url,
                "https://login.microsoftonline.com/organizations/oauth2/v2.0/token"
            );
            let form = fields(&request.body.as_ref().unwrap().0);
            assert_eq!(form["client_id"], CLIENT);
            assert!(!form.contains_key("client_secret") && request.authorization.is_none());
            form
        })
        .collect();
    assert_eq!(forms[0]["code"], "sample+code");
    assert_eq!(forms[0]["redirect_uri"], redirect);
    let verifier = PkceCodeVerifier::new(forms[0]["code_verifier"].clone());
    assert_eq!(
        PkceCodeChallenge::from_code_verifier_sha256(&verifier).as_str(),
        challenge
    );
    assert_eq!(forms[1]["scope"], Audience::PowerBi.scope());
    assert_eq!(forms[1]["refresh_token"], "refresh-one");
    assert_eq!(forms[2]["scope"], Audience::Fabric.scope());
    assert_eq!(forms[2]["refresh_token"], "refresh-two");
}

#[test]
fn errors_show_the_numeric_entra_code_without_echoing_raw_details() {
    let error = refused(
        "invalid_client",
        Some("AADSTS70011: test-sensitive-value\r\nTrace ID: unused"),
    )
    .to_string();
    assert!(error.contains("AADSTS70011"));
    assert!(!error.contains("sensitive") && !error.contains("Trace"));
    let error = refused(
        "invalid_request",
        Some("AADSTS70007: Unsupported response mode. Trace ID: unused"),
    )
    .to_string();
    assert!(error.contains("AADSTS70007") && error.contains("browser response mode"));
    assert!(!error.contains("Trace"));
    let error = refused("value-from-callback", Some("other-private-string")).to_string();
    assert!(!error.contains("value-from-callback") && !error.contains("private-string"));
}

#[test]
fn cancellation_leaves_the_browser_closed() {
    let transport = Rc::new(TokenEndpoint::default());
    let unopened = |_: &str| panic!("browser opened");
    assert!(Session::login_with(&AtomicBool::new(true), &transport, unopened).is_err());
    assert!(transport.requests.borrow().is_empty());
}
