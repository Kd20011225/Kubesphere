//! OpenAPI fragment for the identity crate.

use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    components(schemas(platform_common::principal::Principal,)),
    tags((name = "identity", description = "OIDC authentication + RBAC (M2)"))
)]
pub struct IdentityApiDoc;
