//! Dumps the merged OpenAPI document to stdout.
//!
//! Used by CI to diff the rendered spec against the checked-in
//! `api/openapi.json`, so API changes are always reviewed.

use platform_core::openapi::build_openapi;
use utoipa::OpenApi;

fn main() {
    let doc = build_openapi(vec![
        reservation::openapi::ReservationApiDoc::openapi(),
        kubernetes::openapi::KubernetesApiDoc::openapi(),
    ]);
    match doc.to_json() {
        Ok(json) => println!("{json}"),
        Err(err) => {
            eprintln!("failed to serialize OpenAPI document: {err}");
            std::process::exit(1);
        }
    }
}
