use std::collections::BTreeMap;

use popup_secrets_to_ai::{RequestStatus, SecretField, SecretService};
use reqwest::header::{ORIGIN, REFERRER_POLICY};
use url::Url;

#[tokio::test]
async fn submits_multiple_secrets_without_returning_values() {
    let temporary = tempfile::tempdir().unwrap();
    let service = SecretService::new(temporary.path()).unwrap();
    let request = service
        .request(
            vec![
                SecretField::new("FIRST_TOKEN", Some("First test credential".into())),
                SecretField::new("SECOND_TOKEN", None),
            ],
            "Exercise the local form".into(),
            false,
        )
        .await
        .unwrap();
    let url = request.url.unwrap();
    let origin = origin_of(&url);
    let client = reqwest::Client::new();

    let page = client.get(&url).send().await.unwrap();
    assert_eq!(page.status(), reqwest::StatusCode::OK);
    assert_eq!(page.headers()[REFERRER_POLICY], "no-referrer");
    let body = page.text().await.unwrap();
    assert!(body.contains("FIRST_TOKEN"));
    assert!(body.contains("Exercise the local form"));

    let response = client
        .post(&url)
        .header(ORIGIN, origin)
        .form(&[
            ("action", "save"),
            ("FIRST_TOKEN", "fake-first-value"),
            ("SECOND_TOKEN", "fake-second-value"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert!(!response.text().await.unwrap().contains("fake-first-value"));

    let result = service.wait(&request.request_id, Some(5)).await.unwrap();
    assert_eq!(result.status, RequestStatus::Ready);
    assert!(
        !serde_json::to_string(&result)
            .unwrap()
            .contains("fake-first-value")
    );
    assert_eq!(
        service
            .store()
            .values_for(&["FIRST_TOKEN".into(), "SECOND_TOKEN".into()])
            .unwrap(),
        BTreeMap::from([
            ("FIRST_TOKEN".into(), "fake-first-value".into()),
            ("SECOND_TOKEN".into(), "fake-second-value".into()),
        ])
    );
}

#[tokio::test]
async fn blank_fields_keep_existing_secrets() {
    let temporary = tempfile::tempdir().unwrap();
    let service = SecretService::new(temporary.path()).unwrap();
    service
        .store()
        .save_many(BTreeMap::from([("TOKEN".into(), "original".into())]))
        .unwrap();
    let request = service
        .request(
            vec![SecretField::new("TOKEN", None)],
            "Verify non-destructive updates".into(),
            false,
        )
        .await
        .unwrap();
    let url = request.url.unwrap();
    let response = reqwest::Client::new()
        .post(&url)
        .header(ORIGIN, origin_of(&url))
        .form(&[("action", "save"), ("TOKEN", "")])
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    assert_eq!(
        service
            .wait(&request.request_id, Some(5))
            .await
            .unwrap()
            .status,
        RequestStatus::Ready
    );
    assert_eq!(
        service.store().values_for(&["TOKEN".into()]).unwrap()["TOKEN"],
        "original"
    );
}

#[tokio::test]
async fn rejects_cross_origin_posts_and_bad_tokens() {
    let temporary = tempfile::tempdir().unwrap();
    let service = SecretService::new(temporary.path()).unwrap();
    let request = service
        .request(
            vec![SecretField::new("TOKEN", None)],
            "Verify browser protections".into(),
            false,
        )
        .await
        .unwrap();
    let url = request.url.unwrap();
    let client = reqwest::Client::new();
    let rejected = client
        .post(&url)
        .header(ORIGIN, "https://attacker.invalid")
        .form(&[("action", "save"), ("TOKEN", "fake")])
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), reqwest::StatusCode::FORBIDDEN);
    assert_eq!(
        service
            .wait(&request.request_id, Some(1))
            .await
            .unwrap()
            .status,
        RequestStatus::TimedOut
    );

    let bad_url = Url::parse(&url).unwrap();
    let bad_url = bad_url.join("/request/not-the-right-token").unwrap();
    assert_eq!(
        client.get(bad_url).send().await.unwrap().status(),
        reqwest::StatusCode::NOT_FOUND
    );

    client
        .post(&url)
        .header(ORIGIN, origin_of(&url))
        .form(&[("action", "cancel")])
        .send()
        .await
        .unwrap();
    assert_eq!(
        service
            .wait(&request.request_id, Some(5))
            .await
            .unwrap()
            .status,
        RequestStatus::Cancelled
    );
    assert!(service.store().names().unwrap().is_empty());
}

fn origin_of(url: &str) -> String {
    let parsed = Url::parse(url).unwrap();
    parsed.origin().ascii_serialization()
}
