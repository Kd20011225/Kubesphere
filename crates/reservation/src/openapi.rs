//! OpenAPI specification fragment contributed by this extension.
//! platform-core merges it into the platform-wide document.

use platform_common::error::ErrorBody;
use utoipa::OpenApi;

use crate::{
    domain::ReservationStatus,
    handler::{
        cluster::{ClusterResponse, CreateClusterRequest},
        reservation::{CreateReservationRequest, ReservationResponse},
    },
};

#[derive(OpenApi)]
#[openapi(
    paths(
        crate::handler::cluster::create_cluster,
        crate::handler::cluster::get_cluster,
        crate::handler::reservation::create_reservation,
        crate::handler::reservation::release_reservation,
    ),
    components(schemas(
        CreateClusterRequest,
        ClusterResponse,
        CreateReservationRequest,
        ReservationResponse,
        ReservationStatus,
        ErrorBody,
    )),
    tags((name = "reservation", description = "CPU reservation extension"))
)]
pub struct ReservationApiDoc;
