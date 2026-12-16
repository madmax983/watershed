//! Entry 61: `dangerously_skip_sns_verification` on one router.
//!
//! The payloads are the ones `build_ses_route` reads: header
//! `x-amz-sns-message-type: Notification` and a JSON body with `Type` and a
//! base64 RFC 822 `Message` (autumn-web `src/inbound_mail.rs`).

use std::sync::atomic::{AtomicUsize, Ordering};

use autumn_web::inbound_mail::{
    InboundEmail, InboundMailEndpointConfig, InboundMailHandlerInfo, InboundMailRouter,
    ProcessingMode, RecipientPattern,
};
use autumn_web::prelude::*;
use autumn_web::test::{TestApp, TestClient};
use base64::Engine as _;

const TOPIC: &str = "arn:aws:sns:eu-west-1:123456789012:gauge-alerts";

/// Mail that each test delivers, by subject.
static DELIVERED: AtomicUsize = AtomicUsize::new(0);

#[allow(
    clippy::needless_pass_by_value,
    reason = "the handler type of InboundMailHandlerInfo takes the email by value"
)]
fn count_delivery(
    email: InboundEmail,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = AutumnResult<()>> + Send + 'static>> {
    if email.subject == "Gauge alert: upper-ford" {
        DELIVERED.fetch_add(1, Ordering::SeqCst);
    }
    Box::pin(async { Ok(()) })
}

#[get("/ping")]
async fn ping() -> &'static str {
    "pong"
}

fn router(skip: bool, topic: Option<&str>) -> InboundMailRouter {
    let mut endpoint = InboundMailEndpointConfig::ses("/inbound/ses");
    if let Some(topic) = topic {
        endpoint = endpoint.with_topic_arn(topic);
    }
    let router = InboundMailRouter::new()
        .endpoint(endpoint)
        .handler(InboundMailHandlerInfo {
            name: "gauge_alerts",
            pattern: RecipientPattern::Any,
            processing: ProcessingMode::Sync,
            handler: count_delivery,
        });
    if skip {
        router.dangerously_skip_sns_verification()
    } else {
        router
    }
}

fn app(router: InboundMailRouter) -> TestClient {
    TestApp::new()
        .inbound_mail_router(router)
        .routes(routes![ping])
        .build()
}

/// An unsigned SNS notification that carries one alert mail.
fn unsigned_notification(topic: &str) -> String {
    let raw = "From: gauge@upper-ford.example\r\n\
               To: duty@basin.example\r\n\
               Subject: Gauge alert: upper-ford\r\n\
               \r\n\
               Stage above 300 cm.";
    serde_json::json!({
        "Type": "Notification",
        "TopicArn": topic,
        "Message": base64::engine::general_purpose::STANDARD.encode(raw),
    })
    .to_string()
}

async fn post(client: &TestClient, body: String) -> u16 {
    client
        .post("/inbound/ses")
        .header("x-amz-sns-message-type", "Notification")
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .status
        .as_u16()
}

/// One test, so the delivery counter sees each step in order.
#[tokio::test]
async fn the_skip_applies_to_its_own_router_only() {
    DELIVERED.store(0, Ordering::SeqCst);
    let skipping = app(router(true, Some(TOPIC)));
    let verifying = app(router(false, Some(TOPIC)));

    // Happy path: the skipping router takes an unsigned notification.
    assert_eq!(post(&skipping, unsigned_notification(TOPIC)).await, 200);
    assert_eq!(DELIVERED.load(Ordering::SeqCst), 1);

    // The skip also skips the TopicArn binding.
    let other_topic = "arn:aws:sns:eu-west-1:999999999999:stranger";
    assert_eq!(
        post(&skipping, unsigned_notification(other_topic)).await,
        200
    );
    assert_eq!(DELIVERED.load(Ordering::SeqCst), 2);

    // A router in the same process without the skip still verifies.
    assert_eq!(post(&verifying, unsigned_notification(TOPIC)).await, 401);
    assert_eq!(DELIVERED.load(Ordering::SeqCst), 2, "no delivery");

    // Boundary: the skip does not replace the topic ARN. With none, 503.
    let no_topic = app(router(true, None));
    assert_eq!(post(&no_topic, unsigned_notification(TOPIC)).await, 503);

    // Boundary: the skip does not accept a body that is not JSON.
    assert_eq!(post(&skipping, "not json".to_owned()).await, 400);
    assert_eq!(DELIVERED.load(Ordering::SeqCst), 2);
}
