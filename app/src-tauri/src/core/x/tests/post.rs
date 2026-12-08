//! Publishing against the fake X.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::*;

const UPLOAD: &str = "/2/media/upload";
const TWEETS: &str = "/2/tweets";
const STATUS: &str = "/2/media/upload?media_id=777&command=STATUS";
const TOKEN: &str = "/2/oauth2/token";
const MIB: usize = 1024 * 1024;

fn reply(status: u16, body: impl Into<String>) -> Reply {
    Reply { status, headers: Vec::new(), body: body.into() }
}

/// A willing X where `answers` may take over any request.
fn x_where(answers: impl Fn(&Request) -> Option<Reply> + Send + Sync + 'static) -> FakeX {
    let issued = AtomicUsize::new(0);
    FakeX::replying(move |request| {
        answers(request).unwrap_or_else(|| match request.path.as_str() {
            TOKEN => reply(200, grant(issued.fetch_add(1, Ordering::SeqCst) + 1)),
            UPLOAD => reply(200, r#"{"data":{"id":"777"}}"#),
            TWEETS => reply(201, r#"{"data":{"id":"12345","text":"hi"}}"#),
            _ => reply(200, "{}"),
        })
    })
}

fn posting_x() -> FakeX {
    x_where(|_| None)
}

fn x_failing(path: &'static str, status: u16, body: &'static str) -> FakeX {
    x_where(move |request| (request.path == path).then(|| reply(status, body)))
}

fn connected(url: &str) -> Setup {
    let setup = setup(url);
    setup.store.put(7200);
    setup
}

fn image_of(header: &[u8], length: usize) -> String {
    let mut bytes = header.to_vec();
    bytes.resize(length, 0);
    STANDARD.encode(bytes)
}

fn png() -> String {
    image_of(b"\x89PNG\r\n\x1A\n", 64)
}

fn failure(result: Result<Post, Error>) -> String {
    result.unwrap_err().to_string()
}

fn sent(request: &Request) -> Value {
    serde_json::from_str(&request.body).unwrap()
}

#[test]
fn a_post_with_an_image_is_uploaded_and_published() {
    let x = posting_x();
    let setup = connected(&x.url);

    let post = setup.account.publish(CONNECTION, "  hello \n", Some(&png())).unwrap();

    assert_eq!(post, Post { id: "12345".into(), url: "https://x.com/captio_test/status/12345".into() });
    let upload = &x.requests(UPLOAD)[0];
    assert_eq!(upload.authorization, "Bearer access-0");
    assert_eq!(upload.content_type, "application/json");
    assert_eq!(sent(upload), json!({ "media": png(), "media_category": "tweet_image" }));
    let tweet = &x.requests(TWEETS)[0];
    assert_eq!(tweet.authorization, "Bearer access-0");
    assert_eq!(sent(tweet), json!({ "text": "hello", "media": { "media_ids": ["777"] } }));
    assert!(x.requests(TOKEN).is_empty());
}

#[test]
fn what_is_absent_is_left_out_of_the_post() {
    let x = posting_x();
    let setup = connected(&x.url);

    setup.account.publish(CONNECTION, "only text", None).unwrap();
    setup.account.publish(CONNECTION, "  ", Some(&png())).unwrap();

    let tweets = x.requests(TWEETS);
    assert_eq!(sent(&tweets[0]), json!({ "text": "only text" }));
    assert_eq!(sent(&tweets[1]), json!({ "media": { "media_ids": ["777"] } }));
    assert_eq!(x.requests(UPLOAD).len(), 1);
}

#[test]
fn unsuitable_input_is_refused_before_any_request() {
    let x = posting_x();
    let setup = setup(&x.url);
    // expired, so that even asking for the token would show
    setup.store.put(0);
    let too_large = image_of(b"\xFF\xD8\xFF", 5 * MIB + 1);
    for (text, image, expected) in [
        (" \n ", None, Error::EmptyPost),
        ("hi", Some("not base64!"), Error::UnreadableImage),
        ("hi", Some(""), Error::UnsupportedImage),
        ("hi", Some(&*STANDARD.encode("<svg/>")), Error::UnsupportedImage),
        ("hi", Some(&*STANDARD.encode("RIFF0000WAVE")), Error::UnsupportedImage),
        ("hi", Some(too_large.as_str()), Error::ImageTooLarge),
    ] {
        assert_eq!(failure(setup.account.publish(CONNECTION, text, image)), expected.to_string());
    }
    assert!(lock(&x.seen).is_empty());
}

#[test]
fn every_supported_type_is_accepted_up_to_the_limit() {
    let x = posting_x();
    let setup = connected(&x.url);
    let headers: [&[u8]; 5] = [b"\xFF\xD8\xFF", b"\x89PNG\r\n\x1A\n", b"GIF87a", b"GIF89a", b"RIFF\0\0\0\0WEBP"];
    for header in headers {
        setup.account.publish(CONNECTION, "", Some(&image_of(header, 32))).unwrap();
    }
    let categories: Vec<Value> = x.requests(UPLOAD).iter().map(|r| sent(r)["media_category"].clone()).collect();
    assert_eq!(categories, ["tweet_image", "tweet_image", "tweet_gif", "tweet_gif", "tweet_image"]);
    setup.account.publish(CONNECTION, "", Some(&image_of(b"\xFF\xD8\xFF", 5 * MIB))).unwrap();

    assert_eq!(x.requests(TWEETS).len(), 6);
}

#[test]
fn publishing_needs_a_connected_account() {
    let x = posting_x();
    let setup = setup(&x.url);

    assert_eq!(failure(setup.account.publish(CONNECTION, "hi", Some(&png()))), Error::NotConnected.to_string());
    assert!(lock(&x.seen).is_empty());
}

#[test]
fn the_link_does_without_an_unknown_name() {
    let x = posting_x();
    let setup = connected(&x.url);
    let tokens = Tokens { username: None, ..setup.store.stored().unwrap() };
    setup.store.memory.save(&serde_json::to_vec(&tokens).unwrap()).unwrap();

    let post = setup.account.publish(CONNECTION, "hi", None).unwrap();

    assert_eq!(post.url, "https://x.com/i/web/status/12345");
}

#[test]
fn a_401_refreshes_once_and_repeats_the_request() {
    for path in [UPLOAD, TWEETS] {
        let x = x_where(move |request| {
            (request.path == path && request.authorization == "Bearer access-0").then(|| reply(401, "{}"))
        });
        let setup = connected(&x.url);

        setup.account.publish(CONNECTION, "hi", Some(&png())).unwrap();

        assert_eq!(x.requests(TOKEN).len(), 1, "{path}");
        assert_eq!(x.requests(TOKEN)[0].form["refresh_token"], "refresh-0", "{path}");
        let attempts = x.requests(path);
        assert_eq!(attempts.len(), 2, "{path}");
        assert_eq!(attempts[1].authorization, "Bearer access-1", "{path}");
        assert_eq!(setup.store.stored().unwrap().refresh, "refresh-1", "{path}");
    }
}

#[test]
fn a_second_401_ends_the_publish() {
    for (path, tweets) in [(UPLOAD, 0), (TWEETS, 2)] {
        let x = x_failing(path, 401, "{}");
        let setup = connected(&x.url);

        assert_eq!(failure(setup.account.publish(CONNECTION, "hi", Some(&png()))), Error::AccessRejected.to_string());
        assert_eq!(x.requests(TOKEN).len(), 1);
        assert_eq!(x.requests(path).len(), 2);
        assert_eq!(x.requests(TWEETS).len(), tweets);
    }

    // one refresh for the whole publish, not one for each request
    let x = x_where(|request| match (request.path.as_str(), request.authorization.as_str()) {
        (UPLOAD, "Bearer access-0") | (TWEETS, _) => Some(reply(401, "{}")),
        _ => None,
    });
    let setup = connected(&x.url);

    assert_eq!(failure(setup.account.publish(CONNECTION, "hi", Some(&png()))), Error::AccessRejected.to_string());
    assert_eq!(x.requests(TOKEN).len(), 1);
    assert_eq!(x.requests(TWEETS).len(), 1);
}

#[test]
fn a_refused_refresh_after_a_401_asks_to_connect_again() {
    let x = x_where(|request| match request.path.as_str() {
        TWEETS => Some(reply(401, "{}")),
        TOKEN => Some(reply(400, r#"{"error":"invalid_grant"}"#)),
        _ => None,
    });
    let setup = connected(&x.url);

    assert_eq!(failure(setup.account.publish(CONNECTION, "hi", None)), Error::ReconnectRequired.to_string());
    assert!(setup.store.stored().is_none());
    assert_eq!(x.requests(TWEETS).len(), 1);
}

#[test]
fn only_the_token_that_was_rejected_is_expired() {
    let x = posting_x();
    let setup = connected(&x.url);

    setup.account.expire("an-older-token").unwrap();
    assert_eq!(setup.account.access_token().unwrap(), "access-0");
    assert!(x.requests(TOKEN).is_empty());

    setup.account.expire("access-0").unwrap();
    assert_eq!(setup.account.access_token().unwrap(), "access-1");
}

#[test]
fn a_rotated_pair_survives_a_keychain_failure_during_publish() {
    let x = x_where(|request| {
        (request.path == TWEETS && request.authorization == "Bearer access-0").then(|| reply(401, "{}"))
    });
    let setup = connected(&x.url);
    // marking as expired and the check before the refresh succeed, saving the new pair fails
    *lock(&setup.store.broken) = Some(3..=3);

    assert!(matches!(setup.account.publish(CONNECTION, "hi", None), Err(Error::Keychain(_))));
    setup.account.publish(CONNECTION, "hi", None).unwrap();

    assert_eq!(x.requests(TOKEN).len(), 1);
    assert_eq!(setup.store.stored().unwrap().refresh, "refresh-1");
}

#[test]
fn a_refusal_is_explained() {
    let cases = [
        (402, "{}", Error::NoCredits),
        (429, "{}", Error::RateLimited(None)),
        (403, r#"{"title":"Forbidden","detail":"Duplicate content."}"#, Error::Refused("Duplicate content.".into())),
        (400, r#"{"errors":[{"message":"Too long."}]}"#, Error::Refused("Too long.".into())),
        (403, "<html>", Error::Refused("HTTP 403".into())),
        (403, r#"{"detail":"bad access-0"}"#, Error::Refused("bad ***".into())),
    ];
    for (status, body, expected) in cases {
        for path in [UPLOAD, TWEETS] {
            let x = x_failing(path, status, body);
            let setup = connected(&x.url);

            assert_eq!(failure(setup.account.publish(CONNECTION, "hi", Some(&png()))), expected.to_string(), "{path}");
            assert_eq!(x.requests(path).len(), 1);
            assert_eq!(x.requests(TWEETS).len(), usize::from(path == TWEETS));
        }
    }
}

#[test]
fn a_rate_limit_says_how_long_to_wait() {
    let reset: fn() -> Vec<(&'static str, String)> = || vec![("x-rate-limit-reset", (now() + 600).to_string())];
    let after: fn() -> Vec<(&'static str, String)> = || vec![("retry-after", "30".into())];
    let stale: fn() -> Vec<(&'static str, String)> =
        || vec![("x-rate-limit-reset", "1".into()), ("retry-after", "7200".into())];
    for (headers, expected) in [(reset, "через 10 мин."), (after, "через 30 с."), (stale, "через 2 ч 0 мин.")]
    {
        let x = x_where(move |request| {
            (request.path == TWEETS).then(|| Reply { status: 429, headers: headers(), body: "{}".into() })
        });
        let setup = connected(&x.url);

        let message = failure(setup.account.publish(CONNECTION, "hi", None));

        assert!(message.ends_with(expected), "{message}");
    }
}

#[test]
fn an_unconfirmed_post_is_reported_and_not_repeated() {
    let answers = [
        (0, ""),
        (500, "{}"),
        (503, ""),
        (307, ""),
        (201, "<html>"),
        (201, r#"{"data":{}}"#),
        (201, r#"{"data":{"id":"../evil"}}"#),
    ];
    for (status, body) in answers {
        let x = x_where(move |request| {
            (request.path == TWEETS).then(|| Reply {
                status,
                headers: vec![("Location", "/2/elsewhere".into())],
                body: body.into(),
            })
        });
        let setup = connected(&x.url);

        let message = failure(setup.account.publish(CONNECTION, "hi", None));

        assert_eq!(message, Error::PostUnconfirmed.to_string(), "{status} {body}");
        assert_eq!(x.requests(TWEETS).len(), 1, "{status} {body}");
        assert!(x.requests("/2/elsewhere").is_empty());
        assert!(x.requests(TOKEN).is_empty());
    }
}

#[test]
fn a_post_that_x_answers_too_late_is_unconfirmed() {
    let x = x_where(|request| {
        if request.path == TWEETS {
            std::thread::sleep(Duration::from_secs(2));
        }
        None
    });
    let setup = setup_with(&x.url, |config| config.post_timeout = Duration::from_millis(300));
    setup.store.put(7200);

    assert_eq!(failure(setup.account.publish(CONNECTION, "hi", None)), Error::PostUnconfirmed.to_string());
    assert_eq!(x.requests(TWEETS).len(), 1);
}

#[test]
fn a_post_that_never_left_is_a_plain_network_error() {
    let nothing = format!("http://127.0.0.1:{}", free_port());
    for image in [None, Some(png())] {
        let setup = connected(&nothing);

        assert_eq!(failure(setup.account.publish(CONNECTION, "hi", image.as_deref())), Error::Network.to_string());
    }
}

#[test]
fn a_failed_upload_publishes_nothing_and_says_nothing_of_the_post() {
    for (status, body, expected) in [
        (0, "", Error::Network),
        (500, "", Error::Unavailable(500)),
        (200, "<html>", Error::BadResponse),
        (200, r#"{"data":{"id":""}}"#, Error::BadResponse),
    ] {
        let x = x_failing(UPLOAD, status, body);
        let setup = connected(&x.url);

        assert_eq!(failure(setup.account.publish(CONNECTION, "hi", Some(&png()))), expected.to_string());
        assert!(x.requests(TWEETS).is_empty());
    }
}

#[test]
fn a_second_publish_is_refused_while_one_runs() {
    let gated = gated_x(TWEETS);
    let setup = connected(&gated.x.url);

    std::thread::scope(|scope| {
        let first = scope.spawn(|| setup.account.publish(CONNECTION, "one", None));
        gated.arrived.recv_timeout(Duration::from_secs(10)).unwrap();

        assert_eq!(failure(setup.account.publish(CONNECTION, "two", None)), Error::PublishInProgress.to_string());

        gated.release.send(()).unwrap();
        // the gated fake answers `{}`, which names no post
        assert_eq!(failure(first.join().unwrap()), Error::PostUnconfirmed.to_string());
    });

    assert_eq!(gated.x.requests(TWEETS).len(), 1);
    // and the next one may start
    assert_ne!(failure(setup.account.publish(CONNECTION, "", None)), Error::PublishInProgress.to_string());
}

#[test]
fn a_post_is_opened_by_its_number_only() {
    let setup = connected("http://127.0.0.1:9");

    setup.account.open_post("12345").unwrap();
    assert_eq!(setup.opened.try_recv().unwrap(), "https://x.com/captio_test/status/12345");

    for id in ["", "12a", "1/../2", "https://example.com", "١٢", "123456789012345678901"] {
        assert!(matches!(setup.account.open_post(id), Err(Error::InvalidPostId)), "{id}");
    }
    assert!(setup.opened.try_recv().is_err());
}

#[test]
fn links_are_found_with_a_bias_towards_yes() {
    for text in [
        "https://example.com/a",
        "see HTTP://localhost",
        "example.com",
        "go to www.example.co.uk, now",
        "(t.co)",
        "сайт.рф",
        "cafe\u{301}.com",
        "xn--80aswg.xn--p1ai",
        // not a link, but not worth the risk of understating the price
        "photo.jpg",
        "me@example.com",
    ] {
        assert!(has_link(text), "{text}");
    }
    for text in ["", "Hello. World", "version 3.14", "e.g. this", "wait...what", "the end.", ".net", "a . com"] {
        assert!(!has_link(text), "{text}");
    }
}

/// Replaces the stored pair with that of another login.
fn reconnect(store: &Store) {
    let other = Tokens {
        access: "other-access".into(),
        refresh: "other-refresh".into(),
        username: Some("other".into()),
        connection_id: "connection-1".into(),
        ..store.stored().unwrap()
    };
    store.memory.save(&serde_json::to_vec(&other).unwrap()).unwrap();
}

#[test]
fn a_post_confirmed_for_another_login_is_not_sent() {
    let x = posting_x();
    let setup = setup(&x.url);
    // expired, so that a refresh of the wrong pair would show
    setup.store.put(0);

    for image in [None, Some(png())] {
        let result = setup.account.publish("connection-9", "hi", image.as_deref());

        assert_eq!(failure(result), Error::AccountChanged.to_string());
    }
    assert!(lock(&x.seen).is_empty());
}

#[test]
fn an_account_changed_during_a_publish_receives_nothing() {
    // the upload succeeds, or is answered 401 so that the retry is what meets the new account
    for upload_status in [200, 401] {
        let (arrive, arrived) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let x = x_where(move |request| {
            (request.path == UPLOAD).then(|| {
                arrive.send(()).unwrap();
                lock(&released).recv_timeout(Duration::from_secs(10)).unwrap();
                reply(upload_status, r#"{"data":{"id":"777"}}"#)
            })
        });
        let setup = connected(&x.url);
        let image = png();

        std::thread::scope(|scope| {
            let publish = scope.spawn(|| setup.account.publish(CONNECTION, "hi", Some(&image)));
            arrived.recv_timeout(Duration::from_secs(10)).unwrap();
            reconnect(&setup.store);
            release.send(()).unwrap();

            assert_eq!(failure(publish.join().unwrap()), Error::AccountChanged.to_string());
        });

        assert_eq!(lock(&x.seen).len(), 1, "{upload_status}");
        assert_eq!(setup.store.stored().unwrap().refresh, "other-refresh");
    }
}

#[test]
fn the_connection_id_is_new_for_each_login_and_survives_a_refresh() {
    let x = posting_x();
    let setup = setup(&x.url);
    assert_eq!(setup.account.status().unwrap().connection_id, None);
    let log_in = || {
        let login = connect(&setup.account);
        approve(&authorize(&setup.opened));
        login.join().unwrap().unwrap().connection_id.unwrap()
    };

    let first = log_in();
    let second = log_in();

    assert_ne!(first, second);
    setup.account.expire(&setup.store.stored().unwrap().access).unwrap();
    setup.account.access_token().unwrap();
    assert_eq!(setup.account.status().unwrap().connection_id, Some(second));
}

#[test]
fn tokens_stored_without_a_connection_id_keep_working() {
    let x = posting_x();
    let setup = setup(&x.url);
    let old = json!({
        "client_id": CLIENT_ID,
        "access": "access-0",
        "refresh": "refresh-0",
        "expires_at": 0,
        "username": "captio_test",
    });
    setup.store.memory.save(old.to_string().as_bytes()).unwrap();

    let connection = setup.account.status().unwrap().connection_id.unwrap();
    setup.account.publish(&connection, "hi", None).unwrap();

    assert_eq!(setup.account.status().unwrap().connection_id, Some(connection));
}

/// An X whose upload answers `first` and whose status requests answer `later`, in `processing_info`.
fn processing_x(first: Value, later: Value) -> FakeX {
    x_where(move |request| {
        let info = match request.path.as_str() {
            UPLOAD => &first,
            STATUS => &later,
            _ => return None,
        };
        Some(reply(200, json!({ "data": { "id": "777", "processing_info": info } }).to_string()))
    })
}

#[test]
fn a_post_waits_until_x_has_processed_the_image() {
    let x = processing_x(json!({ "state": "pending", "check_after_secs": 1 }), json!({ "state": "succeeded" }));
    let setup = connected(&x.url);

    setup.account.publish(CONNECTION, "hi", Some(&png())).unwrap();

    assert_eq!(x.requests(STATUS).len(), 1);
    assert_eq!(x.requests(STATUS)[0].authorization, "Bearer access-0");
    assert_eq!(x.requests(TWEETS).len(), 1);
}

#[test]
fn an_image_that_x_cannot_get_ready_is_not_posted() {
    let pending = json!({ "state": "in_progress", "check_after_secs": 1 });
    for (first, later, expected, asked) in [
        (json!({ "state": "failed" }), Value::Null, Error::MediaFailed, 0),
        (pending.clone(), json!({ "state": "failed" }), Error::MediaFailed, 1),
        (json!({ "state": "pending", "check_after_secs": 3600 }), Value::Null, Error::MediaNotReady, 0),
    ] {
        let x = processing_x(first, later);
        let setup = connected(&x.url);

        assert_eq!(failure(setup.account.publish(CONNECTION, "hi", Some(&png()))), expected.to_string());
        assert_eq!(x.requests(STATUS).len(), asked);
        assert!(x.requests(TWEETS).is_empty());
    }

    // a status answer that says nothing about the processing
    let x = x_where(move |request| match request.path.as_str() {
        UPLOAD => Some(reply(200, json!({ "data": { "id": "777", "processing_info": pending } }).to_string())),
        STATUS => Some(reply(200, r#"{"data":{"id":"777"}}"#)),
        _ => None,
    });
    let setup = connected(&x.url);

    assert_eq!(failure(setup.account.publish(CONNECTION, "hi", Some(&png()))), Error::BadResponse.to_string());
    assert!(x.requests(TWEETS).is_empty());
}
