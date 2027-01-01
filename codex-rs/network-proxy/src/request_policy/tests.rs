use super::*;
use rama_http::Body;
use rama_http::Method;

#[test]
fn validate_absolute_form_host_header_allows_matching_default_port() {
    let req = Request::builder()
        .method(Method::GET)
        .uri("http://example.com/")
        .header("host", "example.com")
        .body(Body::empty())
        .unwrap();

    assert_eq!(
        validate_absolute_form_host_header(&req, &RequestContext::try_from(&req).unwrap(),),
        Ok(())
    );
}

#[test]
fn validate_absolute_form_host_header_rejects_mismatched_host() {
    let req = Request::builder()
        .method(Method::GET)
        .uri("http://raw.githubusercontent.com/")
        .header("host", "api.github.com")
        .body(Body::empty())
        .unwrap();

    assert_eq!(
        validate_absolute_form_host_header(&req, &RequestContext::try_from(&req).unwrap(),),
        Err("Host header does not match request target")
    );
}

#[test]
fn validate_absolute_form_host_header_rejects_missing_non_default_port() {
    let req = Request::builder()
        .method(Method::GET)
        .uri("http://example.com:8080/")
        .header("host", "example.com")
        .body(Body::empty())
        .unwrap();

    assert_eq!(
        validate_absolute_form_host_header(&req, &RequestContext::try_from(&req).unwrap(),),
        Err("Host header does not match request target")
    );
}
