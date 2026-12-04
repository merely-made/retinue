// Copyright 2026 Mark Alan Boykin
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
// SPDX-License-Identifier: MPL-2.0

//! Serving a station's route through Djinn's door (station route plan, SR3).
//!
//! The station's host connects to Djinn's projection-provider route, offers
//! this route under a declaration that names both, and answers one
//! [`crate::Viewer`] per application Djinn admits. Who may offer and who may
//! view are the owner's policy at Djinn; nothing here decides either.

use std::fmt;

use graphshell_door::projection_offer::{PROJECTION_PROVIDER_ROUTE, ViewerContext};
use graphshell_door::projection_provider;
use ostiary::app_admission::{AppId, AppRouteId};
use ostiary::app_client::{AppClientError, AppConnection};
use ostiary::declaration::{AppDeclaration, NamePattern, OfferedProjection};

use crate::StationRoute;

/// What a station's host offers at Djinn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The application offering it, as Djinn knows it.
    pub app: AppId,
    /// The route viewers open.
    pub route: AppRouteId,
    /// What the owner sees the offer called.
    pub label: String,
    /// The most viewers answered at once; Djinn's own limit also holds.
    pub max_sessions: usize,
    /// Djinn's endpoint, when it is not the configured one.
    pub endpoint: Option<String>,
}

impl Offer {
    /// An offer by application `app` of `route`, at the configured Djinn.
    ///
    /// # Errors
    /// When `route` is not a valid route name.
    pub fn new(
        app: &str,
        route: &str,
        label: impl Into<String>,
        max_sessions: usize,
    ) -> Result<Self, ServeError> {
        Ok(Self {
            app: AppId::new(app),
            route: AppRouteId::new(route).map_err(|_| ServeError::Route)?,
            label: label.into(),
            max_sessions,
            endpoint: None,
        })
    }
}

/// Why a route stopped being served, or never was.
#[derive(Debug)]
pub enum ServeError {
    /// A route name is not valid.
    Route,
    /// The connection or the offer was refused, or the connection ended.
    Door(AppClientError),
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Route => f.write_str("a route name is not valid"),
            Self::Door(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ServeError {}

/// `declaration` with Djinn's provider route among those it opens and
/// `route` among those it offers. What it already names is kept.
#[must_use]
pub fn offering(mut declaration: AppDeclaration, route: &AppRouteId, label: &str) -> AppDeclaration {
    let provider = NamePattern::exact(PROJECTION_PROVIDER_ROUTE);
    if !declaration.routes.contains(&provider) {
        declaration.routes.push(provider);
    }
    if declaration.offer(route).is_none() {
        declaration.offers.push(OfferedProjection {
            route: route.clone(),
            label: label.into(),
        });
    }
    declaration
}

/// The name a waiting request records for a viewer: the application Djinn
/// asserts, or the viewer's subject when Djinn names none.
#[must_use]
pub fn viewer_name(context: &ViewerContext) -> String {
    match &context.application {
        Some(app) => app.as_str().to_owned(),
        None => {
            let subject: String = context.subject[..4]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!("unnamed viewer {subject}")
        },
    }
}

/// Offers `station` at Djinn and answers its viewers until Djinn withdraws
/// the offer. `declaration` is the host application's own; the provider
/// route and this offer are added to it.
///
/// # Errors
/// When Djinn cannot be reached, refuses the connection or the offer, or the
/// connection ends.
pub async fn serve(
    station: StationRoute,
    offer: Offer,
    declaration: AppDeclaration,
) -> Result<(), ServeError> {
    let provider = AppRouteId::new(PROJECTION_PROVIDER_ROUTE).map_err(|_| ServeError::Route)?;
    let declaration = offering(declaration, &offer.route, &offer.label);
    let connection = match offer.endpoint.as_deref() {
        Some(endpoint) => {
            AppConnection::open_declared_route_at(endpoint, offer.app, provider, declaration).await
        },
        None => AppConnection::open_declared_route(offer.app, provider, declaration).await,
    }
    .map_err(ServeError::Door)?;
    projection_provider::serve(
        connection,
        offer.route,
        offer.label,
        offer.max_sessions,
        move |context: &ViewerContext| Ok(station.viewer(viewer_name(context))),
    )
    .await
    .map_err(ServeError::Door)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route() -> AppRouteId {
        AppRouteId::new("signalman-station").unwrap()
    }

    #[test]
    fn an_offering_adds_the_provider_route_and_the_offer_once() {
        let custody = NamePattern::exact("custody");
        let own = AppDeclaration {
            routes: vec![custody.clone()],
            ..AppDeclaration::default()
        };
        let once = offering(own, &route(), "Home station");
        assert_eq!(once.routes, [custody, NamePattern::exact(PROJECTION_PROVIDER_ROUTE)]);
        assert_eq!(once.offers.len(), 1);
        assert_eq!(once.offer(&route()).unwrap().label, "Home station");
        assert!(once.validate().is_ok());
        assert_eq!(offering(once.clone(), &route(), "Another label"), once);
    }

    #[test]
    fn an_offer_takes_a_valid_route_name_only() {
        let offer = Offer::new("signalman", "signalman-station", "Home station", 4).unwrap();
        assert_eq!(offer.route, route());
        assert_eq!(offer.app, AppId::new("signalman"));
        assert_eq!(offer.endpoint, None);
        assert!(matches!(Offer::new("signalman", "", "Home", 4), Err(ServeError::Route)));
    }

    #[test]
    fn a_viewer_is_named_by_its_application_or_its_subject() {
        let mut context = ViewerContext {
            session: "s".into(),
            subject: [0xab; 32],
            application: Some(AppId::new("turnstone")),
        };
        assert_eq!(viewer_name(&context), "turnstone");
        context.application = None;
        assert_eq!(viewer_name(&context), "unnamed viewer abababab");
    }
}
