use rentnerproxy_app_runtime::provider_result_answers;
use serde_json::{Value, json};

fn answers(profile: &str, request: Value, result: Value) -> bool {
    provider_result_answers(
        &json!({ "profile": profile, "payload": request }),
        &json!({ "profile": profile, "payload": result }),
    )
}

fn items(count: usize) -> Value {
    json!(vec![json!({}); count])
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

#[test]
fn lists_stay_within_the_requested_limit_however_json_writes_it() {
    for limit in ["2", "2.0", "2e0"] {
        let request = parse(&format!(r#"{{"limit":{limit}}}"#));
        assert!(answers(
            "monitoring",
            request.clone(),
            json!({ "samples": items(2) })
        ));
        assert!(!answers(
            "monitoring",
            request,
            json!({ "samples": items(3) })
        ));
        let discovery = parse(&format!(
            r#"{{"connectionId":"docker-one","limit":{limit}}}"#
        ));
        let observed =
            |count| json!({ "connectionId": "docker-one", "observations": items(count) });
        assert!(answers("docker-discovery", discovery.clone(), observed(2)));
        assert!(!answers("docker-discovery", discovery, observed(3)));
    }
}

#[test]
fn each_profile_bounds_its_lists_even_above_the_requested_limit() {
    for limit in ["1000", "1000.0", "1e3"] {
        let request = parse(&format!(r#"{{"limit":{limit}}}"#));
        assert!(answers(
            "monitoring",
            request.clone(),
            json!({ "samples": items(1000) })
        ));
        assert!(!answers(
            "monitoring",
            request,
            json!({ "samples": items(1001) })
        ));
    }
    assert!(!answers(
        "monitoring",
        json!({ "limit": 999 }),
        json!({ "samples": items(1000) })
    ));
    assert!(!answers(
        "monitoring",
        json!({ "limit": 5000 }),
        json!({ "samples": items(1001) })
    ));
    assert!(!answers(
        "docker-discovery",
        json!({ "connectionId": "docker-one", "limit": 500 }),
        json!({ "connectionId": "docker-one", "observations": items(101) })
    ));
    assert!(!answers(
        "docker-discovery",
        json!({ "connectionId": "docker-one", "limit": 1 }),
        json!({ "connectionId": "docker-two", "observations": [] })
    ));
}

#[test]
fn an_applied_load_balancer_revision_is_the_requested_one() {
    let apply = json!({ "action": "apply", "contributionId": "pool", "revision": "7" });
    let status = |status: &str, revision: &str| json!({ "contributionId": "pool", "revisionStatus": { "status": status, "appliedRevision": revision } });
    assert!(answers(
        "load-balancer",
        apply.clone(),
        status("applied", "7")
    ));
    assert!(!answers(
        "load-balancer",
        apply.clone(),
        status("applied", "6")
    ));
    assert!(answers(
        "load-balancer",
        apply.clone(),
        status("rejected", "6")
    ));
    assert!(!answers(
        "load-balancer",
        apply,
        json!({ "contributionId": "other", "revisionStatus": { "status": "unchanged" } })
    ));
    assert!(answers(
        "load-balancer",
        json!({ "action": "readStatus", "contributionId": "pool" }),
        status("applied", "9")
    ));
}

#[test]
fn dns_oidc_and_crowdsec_results_concern_the_same_action_and_resource() {
    let check = json!({ "action": "check", "challengeId": "challenge" });
    assert!(answers(
        "dns",
        check.clone(),
        json!({ "action": "check", "challengeId": "challenge" })
    ));
    assert!(!answers(
        "dns",
        check.clone(),
        json!({ "action": "cleanup", "challengeId": "challenge" })
    ));
    assert!(!answers(
        "dns",
        check,
        json!({ "action": "check", "challengeId": "other" })
    ));
    assert!(answers(
        "oidc",
        json!({ "transactionId": "login" }),
        json!({ "transactionId": "login" })
    ));
    assert!(!answers(
        "oidc",
        json!({ "transactionId": "login" }),
        json!({ "transactionId": "other" })
    ));
    let logs = json!({ "action": "consumeLogs", "batchId": "batch" });
    assert!(answers(
        "crowdsec",
        logs.clone(),
        json!({ "action": "consumeLogs", "batchId": "batch" })
    ));
    assert!(!answers(
        "crowdsec",
        logs.clone(),
        json!({ "action": "consumeLogs", "batchId": "other" })
    ));
    assert!(!answers("crowdsec", logs, json!({ "action": "evaluate" })));
    assert!(answers(
        "crowdsec",
        json!({ "action": "evaluate", "proxyHostId": "host" }),
        json!({ "action": "evaluate" })
    ));
}

#[test]
fn a_result_belongs_to_the_invoked_known_profile() {
    assert!(!provider_result_answers(
        &json!({ "profile": "oidc", "payload": { "transactionId": "login" } }),
        &json!({ "profile": "dns", "payload": { "transactionId": "login" } }),
    ));
    assert!(!answers("unknown", json!({}), json!({})));
}
