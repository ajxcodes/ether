use crate::domain::{
    api_gateway_id, ApiGatewayConfig, ApiGatewayIntegrationRequest, ApiGatewayProvisionRequest,
    ApiGatewayRecord, ApiGatewayRouteRecord, ApiGatewayRouteRequest, EtherError, LambdaRecord,
    SandboxId,
};
use crate::ports::CloudProvisioner;

pub(crate) fn provision_api_gateway(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    sandbox_id: &SandboxId,
    config: &ApiGatewayConfig,
    lambda: &LambdaRecord,
    timeout_ms: u64,
    record: &mut Option<ApiGatewayRecord>,
) -> Result<(), EtherError> {
    let requested_id = api_gateway_id(sandbox_id);
    let name = config.resolved_name(sandbox_id)?;
    let stage_name = config.stage_name().to_string();
    let api_request = ApiGatewayProvisionRequest {
        api_id: requested_id,
        name: name.clone(),
    };
    let api_instance = cloud.ensure_api_gateway_api(endpoint, &api_request)?;
    let api_id = if api_instance.api_id.is_empty() {
        api_request.api_id.clone()
    } else {
        api_instance.api_id.clone()
    };
    let api_name = if api_instance.name.is_empty() {
        name
    } else {
        api_instance.name.clone()
    };
    let base_url = format!(
        "{}/_aws/execute-api/{}/{}",
        endpoint.trim_end_matches('/'),
        api_id,
        stage_name
    );
    *record = Some(ApiGatewayRecord {
        api_id: api_id.clone(),
        name: api_name.clone(),
        stage_name: stage_name.clone(),
        base_url: base_url.clone(),
        api_endpoint: api_instance.api_endpoint.clone(),
        routes: Vec::new(),
        status: "provisioning".to_string(),
    });

    let mut routes = Vec::with_capacity(config.routes().len());
    for route in config.routes() {
        let integration_uri = match (route.lambda(), route.uri()) {
            (Some(function_name), None) => lambda
                .find(function_name)
                .map(|function| function.arn.clone())
                .ok_or_else(|| {
                    EtherError::Runtime(format!(
                        "Lambda function {function_name:?} was not provisioned before it was referenced by API Gateway route {:?}",
                        route.route_key()
                    ))
                })?,
            (None, Some(uri)) => uri.to_string(),
            _ => {
                return Err(EtherError::Runtime(format!(
                    "API Gateway route {:?} must reference exactly one Lambda function or HTTP URI",
                    route.route_key()
                )))
            }
        };
        let integration_request = ApiGatewayIntegrationRequest {
            api_id: api_id.clone(),
            integration_type: route.integration_type().to_string(),
            integration_uri,
            integration_method: route.integration_method().to_string(),
            payload_format_version: route.payload_format_version().to_string(),
        };
        let integration_instance =
            cloud.ensure_api_gateway_integration(endpoint, &integration_request)?;
        let route_request = ApiGatewayRouteRequest {
            api_id: api_id.clone(),
            route_key: route.route_key().to_string(),
            target: format!("integrations/{}", integration_instance.integration_id),
        };
        let route_instance = cloud.ensure_api_gateway_route(endpoint, &route_request)?;
        let path = route.path();
        routes.push(ApiGatewayRouteRecord {
            route_key: route.route_key().to_string(),
            url: format!("{base_url}{path}"),
            path,
            lambda: route.lambda().map(str::to_string),
            uri: route.uri().map(str::to_string),
            integration_id: integration_instance.integration_id,
            route_id: route_instance.route_id,
            status: "available".to_string(),
        });
    }

    let _stage = cloud.ensure_api_gateway_stage(endpoint, &api_id, &stage_name)?;
    let _ready = cloud.wait_until_api_gateway_ready(endpoint, &api_id, &stage_name, timeout_ms)?;
    *record = Some(ApiGatewayRecord {
        api_id,
        name: api_name,
        stage_name,
        base_url,
        api_endpoint: api_instance.api_endpoint,
        routes,
        status: "available".to_string(),
    });
    Ok(())
}

pub(crate) fn cleanup_api_gateway(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    record: &mut ApiGatewayRecord,
    _continue_on_error: bool,
) -> Result<(), EtherError> {
    if record.status == "deleted" {
        return Ok(());
    }
    match cloud.delete_api_gateway_api(endpoint, &record.api_id) {
        Ok(_) => {
            record.mark_deleted();
            Ok(())
        }
        Err(error) => Err(error),
    }
}
