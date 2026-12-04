use rentnerproxy_app_contracts::gateway::{
    self, APP_API_PREFIX, UI_DECLARATION_LIMIT, read_operations, read_ui_declarations,
};
use serde_json::{Value, json};

fn manifest() -> Value {
    json!({
        "permissions": ["read"],
        "capabilities": [{ "id": "proxy.hosts.read.v1", "scope": "proxyHosts" }],
    })
}

fn operation(id: &str) -> Value {
    json!({"post": {
        "operationId": id,
        "x-rentnerproxy-access": {"permissionKey": "read"},
        "requestBody": {"content": {"application/json": {"schema": {"type": "object"}}}},
        "responses": {"200": {"content": {"application/json": {"schema": {
            "$ref": "#/components/schemas/Reply",
        }}}}},
    }})
}

fn api() -> Value {
    json!({
        "paths": { "/app/v1/api/read": operation("read") },
        "components": { "schemas": { "Reply": {
            "type": "object", "properties": { "label": { "type": "string" } },
            "required": ["label"], "additionalProperties": false,
        } } },
    })
}

#[test]
fn gateway_path_items_must_be_inline() {
    let mut document = api();
    document["components"]["pathItems"]["Other"] = operation("other");
    document["paths"]["/app/v1/api/other"] = json!({"$ref": "#/components/pathItems/Other"});
    let result = read_operations(&document, &manifest());
    assert_eq!(result.accepted.keys().collect::<Vec<_>>(), ["read"]);
    assert_eq!(result.rejected.len(), 1);
    assert_eq!(result.rejected[0].code, "unsupportedGatewayPathReference");
    assert_eq!(
        result.rejected[0].pointer,
        "/paths/~1app~1v1~1api~1other/$ref"
    );
}

#[test]
fn access_and_its_policies_require_named_object_members() {
    let mut document = api();
    let capability = json!({"id": "proxy.hosts.read.v1", "scope": "proxyHosts"});
    for access in [
        json!(["read"]),
        json!({"permissionKey":"read", "resource":[capability, "id"]}),
        json!({"permissionKey":"read", "results":[capability, "hosts", "id"]}),
        json!({"permissionKey":"read", "resource":{"capability":["proxy.hosts.read.v1", "proxyHosts"], "resourceIdField":"id"}}),
    ] {
        document["paths"]["/app/v1/api/read"]["post"]["x-rentnerproxy-access"] = access;
        let result = read_operations(&document, &manifest());
        assert!(result.accepted.is_empty());
        assert_eq!(result.rejected[0].code, "invalidOperationAccess");
    }
    document["paths"]["/app/v1/api/read"]["post"]["x-rentnerproxy-access"] = json!({
        "permissionKey":"read", "resource":{"capability":capability, "resourceIdField":"id"}
    });
    assert!(
        read_operations(&document, &manifest())
            .accepted
            .contains_key("read")
    );
}

#[test]
fn invalid_operations_leave_valid_operations_available() {
    let mut document = api();
    document["paths"]["/app/v1/api/mismatch"] = operation("different");
    let result = read_operations(&document, &manifest());
    assert_eq!(result.rejected[0].code, "invalidOperationId");
    assert_eq!(
        result.rejected[0].pointer,
        "/paths/~1app~1v1~1api~1mismatch/post/operationId"
    );
    let accepted = &result.accepted["read"];
    assert!(accepted.request.is_valid(&json!({})));
    assert!(accepted.response.is_valid(&json!({"label": "ok"})));
    assert!(!accepted.response.is_valid(&json!({})));
    assert_eq!(
        serde_json::to_value(&accepted.access).unwrap(),
        json!({"permissionKey": "read"})
    );
}

#[test]
fn gateway_disables_all_operations_above_the_operation_limit() {
    let mut document = api();
    document["paths"] = Value::Object(
        (0..100)
            .map(|index| {
                let id = format!("operation-{index}");
                (format!("{APP_API_PREFIX}{id}"), operation(&id))
            })
            .collect(),
    );
    let result = read_operations(&document, &manifest());
    assert!(result.rejected.is_empty());
    assert_eq!(result.accepted.len(), 100);
    document["paths"]["/app/v1/api/extra"] = operation("extra");
    let result = read_operations(&document, &manifest());
    assert_eq!(result.rejected[0].code, "gatewayOperationLimit");
    assert!(result.accepted.is_empty());
}

#[test]
fn gateway_rejects_schemas_outside_its_schema_subset_and_pattern_budget() {
    let mut document = api();
    let request = "/paths/~1app~1v1~1api~1read/post/requestBody/content/application~1json/schema";
    for schema in [
        json!({"type": "string", "format": "date"}),
        json!({"type": "string", "pattern": "["}),
        json!({"type": "array", "prefixItems": vec![json!({"type": "string", "pattern": "x"}); 9]}),
        json!({"type": "object", "properties": (0..192)
            .map(|index| (format!("field{index}"), json!({"type": "string"})))
            .collect::<serde_json::Map<_, _>>() }),
    ] {
        *document.pointer_mut(request).unwrap() = schema;
        let result = read_operations(&document, &manifest());
        assert!(result.accepted.is_empty());
        assert_eq!(result.rejected[0].code, "invalidRequestSchema");
    }
}

#[test]
fn gateway_results_require_the_declared_capability_and_bound_cursors() {
    let mut document = api();
    let declaration = &mut document["paths"]["/app/v1/api/read"]["post"];
    declaration["x-rentnerproxy-access"]["results"] = json!({
        "capability": {"id": "proxy.hosts.read.v1", "scope": "proxyHosts"},
        "listField": "hosts", "resourceIdField": "id",
    });
    document["components"]["schemas"]["Reply"] = json!({
        "type": "object", "additionalProperties": false,
        "properties": {
            "hosts": {"type": "array", "items": {
                "type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"],
            }},
            "nextCursor": {"type": ["string", "null"]},
        },
    });
    let operations = read_operations(&document, &manifest());
    let response = &operations.accepted["read"].response;
    assert!(response.is_valid(&json!({"hosts": [{"id": "example"}], "nextCursor": null})));
    assert!(response.is_valid(&json!({"hosts": [], "nextCursor": "a".repeat(256)})));
    assert!(!response.is_valid(&json!({"hosts": [], "nextCursor": "a".repeat(257)})));
    assert!(!response.is_valid(&json!({"hosts": [], "nextCursor": "bad cursor"})));
    let mut without_capability = manifest();
    without_capability["capabilities"] = json!([]);
    assert_eq!(
        read_operations(&document, &without_capability).rejected[0].code,
        "invalidOperationAccess"
    );
}

#[test]
fn ui_declarations_default_only_for_absent_members() {
    for document in [json!({}), json!({"x-rentnerproxy-ui": {}})] {
        let declarations = read_ui_declarations(&document).unwrap();
        assert_eq!(declarations.routes, ["overview"]);
        assert!(declarations.dialogs.is_empty());
        assert!(declarations.events.is_empty());
    }
    for value in [json!(null), json!([]), json!([["route"]])] {
        let issue = read_ui_declarations(&json!({"x-rentnerproxy-ui": value}))
            .err()
            .unwrap();
        assert_eq!(issue.code, "invalidUiDeclarations");
        assert_eq!(issue.pointer, "/x-rentnerproxy-ui");
    }
}

#[test]
fn ui_routes_and_metadata_have_independent_limits() {
    let routes: Vec<_> = (0..31).map(|index| format!("page-{index}")).collect();
    let mut document = json!({"x-rentnerproxy-ui": {"routes": routes}});
    let declared = read_ui_declarations(&document).ok().unwrap();
    assert_eq!(declared.routes.len(), 32);
    assert_eq!(declared.routes[0], "overview");
    document["x-rentnerproxy-ui"]["routes"]
        .as_array_mut()
        .unwrap()
        .push(json!("extra"));
    assert_eq!(
        read_ui_declarations(&document).err().unwrap().code,
        "uiDeclarationLimit"
    );

    let key = "x-rentnerproxy-native-ui";
    document[key] = json!({"text": "x".repeat(UI_DECLARATION_LIMIT - 11)});
    assert!(gateway::read_ui_object(&document, key).unwrap().is_some());
    document[key] = json!({"text": "x".repeat(UI_DECLARATION_LIMIT - 10)});
    assert_eq!(
        gateway::read_ui_object(&document, key).unwrap_err().code,
        "uiObjectSizeLimit"
    );
}
